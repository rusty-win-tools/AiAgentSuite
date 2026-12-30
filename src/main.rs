#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ollama;
mod workflow;

use ollama::{Catalog, Client, ENDPOINT};
use pulse_ui::{self as p, Palette, Shell, eframe, egui::*};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Component, Path, PathBuf, Prefix},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};
use workflow::{INSTRUCTIONS, Input, Library, MAX_STEPS, NAME, PROMPT, Plan, Step};

const RUN: usize = 0;
const WORKFLOWS: usize = 1;
const PROFILES: usize = 2;
const RESULTS: usize = 3;
const MODELS: usize = 4;
const FILE: &str = "library.json";

fn main() {
    pulse_ui::run("AiAgentSuite", |_, shell| Studio::new(shell));
}

enum Dialog {
    Review(Plan, Vec<String>),
    DeleteProfile(usize),
    DeleteWorkflow(usize),
    RemoveStep(usize, usize),
    ClearPrompt,
    ClearResults,
    Close,
}

struct Run {
    plan: Plan,
    outputs: Vec<String>,
    selected: usize,
    error: Option<String>,
}

enum Event {
    Models(Result<Catalog, String>),
    Output(String),
    End(Result<(), String>),
}

struct Job {
    client: Client,
    rx: Receiver<Event>,
    since: Instant,
    scanning: bool,
}

impl Job {
    fn start(work: Option<(Plan, Vec<String>)>) -> Result<Self, String> {
        let client = Client::default();
        let (tx, rx) = mpsc::channel();
        let local = client.clone();
        let scanning = work.is_none();
        thread::Builder::new()
            .name("local-ollama".into())
            .spawn(move || {
                let event = match work {
                    None => Event::Models(local.list()),
                    Some((plan, past)) => Event::End(plan.execute(&local, past, |text| {
                        if tx.send(Event::Output(text)).is_err() {
                            local.stop();
                        }
                    })),
                };
                let _ = tx.send(event);
            })
            .map_err(|e| format!("Cannot start local worker: {e}"))?;
        Ok(Self {
            client,
            rx,
            since: Instant::now(),
            scanning,
        })
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.client.stop();
    }
}

struct Studio {
    shell: Shell,
    page: usize,
    library: Library,
    saved: Library,
    read_error: Option<String>,
    workflow: usize,
    profile: usize,
    prompt: String,
    review_error: Option<String>,
    catalog: Catalog,
    checked: bool,
    model_error: Option<String>,
    job: Option<Job>,
    exporting: Option<Receiver<Result<(), String>>>,
    run: Option<Run>,
    dialog: Option<Dialog>,
    closing: bool,
    focus_name: bool,
}

impl Studio {
    fn new(shell: Shell) -> Self {
        let (library, read_error) = match Library::load(&shell.dir.join(FILE)) {
            Ok(lib) => (lib, None),
            Err(error) => (Library::default(), Some(error)),
        };
        Self {
            shell,
            page: RUN,
            saved: library.clone(),
            library,
            read_error,
            workflow: 0,
            profile: 0,
            prompt: String::new(),
            review_error: None,
            catalog: Catalog::default(),
            checked: false,
            model_error: None,
            job: None,
            exporting: None,
            run: None,
            dialog: None,
            closing: false,
            focus_name: false,
        }
    }

    fn save(&mut self) -> bool {
        match self
            .library
            .save(&self.shell.dir.join(FILE), self.read_error.is_some())
        {
            Ok(()) => {
                self.saved = self.library.clone();
                self.read_error = None;
                self.shell
                    .notice("Profiles, workflows and model choices saved locally.");
                true
            }
            Err(error) => {
                self.shell.notice(error);
                false
            }
        }
    }

    fn save_button(&mut self, ui: &mut Ui) {
        let text = if self.library == self.saved {
            "Save setup"
        } else {
            "Save setup *"
        };
        if ui
            .button(text)
            .on_hover_text("Save all profiles and workflows  ·  Ctrl+S")
            .clicked()
        {
            self.save();
        }
    }

    fn check_models(&mut self) {
        if self.job.is_some() {
            return;
        }
        self.review_error = None;
        match Job::start(None) {
            Ok(job) => self.job = Some(job),
            Err(error) => self.shell.notice(error),
        }
    }

    fn review(&mut self) {
        if self.job.is_some() {
            return;
        }
        self.review_error = None;
        match self
            .library
            .plan(self.workflow, &self.prompt, &self.catalog)
        {
            Ok(plan) => self.dialog = Some(Dialog::Review(plan, vec![])),
            Err(error) => self.review_error = Some(error),
        }
    }

    fn start_run(&mut self, plan: Plan, outputs: Vec<String>) {
        match Job::start(Some((plan.clone(), outputs.clone()))) {
            Ok(job) => {
                self.run = Some(Run {
                    plan,
                    selected: outputs.len().saturating_sub(1),
                    outputs,
                    error: None,
                });
                self.job = Some(job);
                self.page = RESULTS;
            }
            Err(error) => self.shell.notice(error),
        }
    }

    fn poll(&mut self) {
        if let Some(rx) = &self.exporting {
            let result = match rx.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Disconnected) => Some(Err("Export stopped unexpectedly.".into())),
                Err(TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                self.exporting = None;
                self.shell
                    .notice(result.err().unwrap_or_else(|| "Transcript saved.".into()));
            }
        }
        while let Some(job) = &self.job {
            let event = match job.rx.try_recv() {
                Ok(event) => event,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    let error =
                        "The local worker ended unexpectedly. Retry when ready.".to_string();
                    if job.scanning {
                        Event::Models(Err(error))
                    } else {
                        Event::End(Err(error))
                    }
                }
            };
            match event {
                Event::Models(result) => {
                    self.checked = true;
                    match result {
                        Ok(catalog) => {
                            self.catalog = catalog;
                            self.model_error = None;
                        }
                        Err(error) => {
                            self.catalog = Catalog::default();
                            self.model_error = Some(error);
                        }
                    }
                    self.job = None;
                }
                Event::Output(text) => {
                    if let Some(run) = &mut self.run {
                        if run.selected + 1 >= run.outputs.len() {
                            run.selected = run.outputs.len();
                        }
                        run.outputs.push(text);
                    }
                }
                Event::End(result) => {
                    if let Some(run) = &mut self.run {
                        run.error = result.err();
                    }
                    self.job = None;
                    if self.page != RESULTS {
                        self.shell.notice("Run ended. Open Results to review.");
                    }
                }
            }
        }
    }

    fn activity(&mut self, ui: &mut Ui) {
        if self.exporting.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Saving transcript…");
            });
        }
        let Some(job) = &self.job else { return };
        let t = self.shell.t;
        ui.horizontal_wrapped(|ui| {
            ui.spinner();
            let text = if job.client.stopped() {
                "Stopping…".to_owned()
            } else if job.scanning {
                "Checking local models…".to_owned()
            } else if let Some(run) = &self.run {
                format!(
                    "Running step {} of {}",
                    (run.outputs.len() + 1).min(run.plan.steps.len()),
                    run.plan.steps.len()
                )
            } else {
                "Working…".into()
            };
            ui.label(RichText::new(text).color(t.accent));
            ui.label(p::small(
                t,
                format!("{} s elapsed", job.since.elapsed().as_secs()),
            ));
            if !job.scanning && self.page != RESULTS && ui.button("View results").clicked() {
                self.page = RESULTS;
            }
            if ui
                .add_enabled(!job.client.stopped(), Button::new("Stop  ·  Esc"))
                .clicked()
            {
                job.client.stop();
            }
        });
    }

    fn model_note(&self, ui: &mut Ui) {
        let t = self.shell.t;
        if self.job.as_ref().is_some_and(|j| j.scanning) {
            ui.label(p::small(t, format!("Contacting {ENDPOINT} only.")));
        } else if let Some(error) = &self.model_error {
            ui.colored_label(t.warning, error);
        } else if !self.checked {
            ui.label(p::small(t, "Not connected. Check models to list installed Ollama weights. Editing works offline."));
        } else if self.catalog.models.is_empty() {
            ui.colored_label(t.warning, "No verified local GGUF models. Set up a local chat model in Ollama, then check again.");
        } else if !self.library.default_model.is_empty()
            && self.catalog.find(&self.library.default_model).is_none()
        {
            ui.colored_label(
                t.warning,
                "The saved default isn't installed. Choose a local model or use profile overrides.",
            );
        } else {
            ui.label(p::small(
                t,
                format!(
                    "Local models at last check: {}. Cloud and unverified entries hidden: {}.",
                    self.catalog.models.len(),
                    self.catalog.skipped
                ),
            ));
        }
    }

    fn default_picker(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Default model");
            if model_picker(
                ui,
                "default",
                &self.catalog,
                &mut self.library.default_model,
                "Choose installed model",
            ) {
                self.review_error = None;
            }
            if ui
                .add_enabled(self.job.is_none(), Button::new("Check models"))
                .clicked()
            {
                self.check_models();
            }
        });
        self.model_note(ui);
    }

    fn workflow_picker(&mut self, ui: &mut Ui) {
        let old = self.workflow;
        let mut current = self.workflow;
        let title = self.library.workflows[current].title();
        ComboBox::from_id_salt("pick_workflow")
            .width(244.)
            .selected_text(title)
            .truncate()
            .show_ui(ui, |ui| {
                for (i, w) in self.library.workflows.iter().enumerate() {
                    ui.selectable_value(
                        &mut current,
                        i,
                        format!("{}. {}  ·  {} steps", i + 1, w.title(), w.steps.len()),
                    );
                }
            });
        if current != old {
            self.workflow = current;
            self.review_error = None;
        }
    }

    fn workbench(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        p::header(ui, "Workbench", |ui| {
            ui.add_enabled_ui(self.job.is_none(), |ui| {
                if p::primary(ui, t, "Review run")
                    .on_hover_text("Ctrl+Enter  ·  Nothing is sent until you approve")
                    .clicked()
                {
                    self.review();
                }
            });
            self.save_button(ui);
        });
        if let Some(error) = &self.review_error {
            ui.colored_label(t.warning, error);
        }
        p::panel(ui, t, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Workflow");
                self.workflow_picker(ui);
                if ui.button("Edit steps").clicked() {
                    self.page = WORKFLOWS;
                }
            });
            let workflow = &self.library.workflows[self.workflow];
            if workflow.steps.is_empty() {
                ui.colored_label(t.warning, "Add a step in Workflows before running.");
            } else {
                ui.horizontal_wrapped(|ui| {
                    for (index, step) in workflow.steps.iter().enumerate() {
                        let profile = self.library.profile(step.profile);
                        let summary = format!("{}. {}", index + 1, compact(&profile.name, 27));
                        if ui
                            .button(RichText::new(summary).color(t.accent))
                            .on_hover_text(format!("Edit {}", profile.title()))
                            .clicked()
                        {
                            self.profile = self
                                .library
                                .profiles
                                .iter()
                                .position(|p| p.id == step.profile)
                                .unwrap();
                            self.page = PROFILES;
                        }
                    }
                });
            }
            ui.separator();
            self.default_picker(ui);
        });
        p::panel(ui, t, |ui| {
            ui.horizontal(|ui| {
                ui.label(p::section("Your prompt"));
                ui.label(p::small(
                    t,
                    format!("{} / {PROMPT}", self.prompt.chars().count()),
                ));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(!self.prompt.is_empty(), Button::new("Clear"))
                        .clicked()
                    {
                        self.dialog = Some(Dialog::ClearPrompt);
                    }
                });
            });
            if multiline(
                ui,
                "prompt",
                &mut self.prompt,
                "Describe a task, paste notes or share the text to refine…",
                PROMPT,
                7,
            )
            .changed()
            {
                self.review_error = None;
            }
            ui.label(p::small(t, "Session only. Review checks the sequence, instructions and local models before sending."));
        });
    }

    fn workflows(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        p::header(ui, "Workflows", |ui| {
            self.save_button(ui);
            if p::primary(ui, t, "Use on workbench").clicked() {
                self.page = RUN;
            }
        });
        p::panel(ui, t, |ui| {
            ui.horizontal_wrapped(|ui| {
                self.workflow_picker(ui);
                let new = ui.button("New").clicked();
                let copy = ui
                    .button("Duplicate")
                    .on_hover_text("Copy steps, keeping the same linked profiles")
                    .clicked();
                if new || copy {
                    match self.library.add_workflow(copy.then_some(self.workflow)) {
                        Ok(i) => {
                            self.workflow = i;
                            self.focus_name = true;
                        }
                        Err(e) => self.shell.notice(e),
                    }
                }
                if ui
                    .add_enabled(self.library.workflows.len() > 1, Button::new("Delete"))
                    .clicked()
                {
                    self.dialog = Some(Dialog::DeleteWorkflow(self.workflow));
                }
            });
            ui.horizontal(|ui| {
                ui.label("Name");
                name_field(
                    ui,
                    &mut self.library.workflows[self.workflow].name,
                    &mut self.focus_name,
                );
            });
        });
        let workflow = &mut self.library.workflows[self.workflow];
        let profiles = &self.library.profiles;
        let count = workflow.steps.len();
        ui.horizontal_wrapped(|ui| {
            ui.label(p::section(format!("Sequence  ·  {count} / {MAX_STEPS}")));
            if ui
                .add_enabled(count < MAX_STEPS, Button::new("+ Add step"))
                .clicked()
            {
                workflow.steps.push(Step {
                    profile: profiles[self.profile].id,
                    input: Input::Previous,
                });
            }
            if ui.button("Manage profiles").clicked() {
                self.page = PROFILES;
            }
        });
        ui.label(p::small(t, "Every step sees the prompt. Choose which completed results to include. The first step always gets the prompt alone."));
        if workflow.steps.is_empty() {
            p::empty(
                ui,
                t,
                "\u{e710}",
                "Start your sequence",
                "Add a step and pick a profile. You can reuse a profile in several steps.",
            );
        }
        let count = workflow.steps.len();
        let mut move_to = None;
        let mut remove = None;
        for (i, step) in workflow.steps.iter_mut().enumerate() {
            ui.push_id(("step", i), |ui| {
                p::panel(ui, t, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        p::badge(ui, t, &format!("{:02}", i + 1));
                        let selected = profiles.iter().find(|p| p.id == step.profile).unwrap();
                        ComboBox::from_id_salt("role")
                            .width(185.)
                            .selected_text(selected.title())
                            .truncate()
                            .show_ui(ui, |ui| {
                                for profile in profiles {
                                    ui.selectable_value(
                                        &mut step.profile,
                                        profile.id,
                                        profile.title(),
                                    );
                                }
                            });
                        if i == 0 {
                            ui.label(p::small(t, "Prompt only"));
                        } else {
                            ComboBox::from_id_salt("route")
                                .width(172.)
                                .selected_text(step.input.label())
                                .show_ui(ui, |ui| {
                                    for input in [Input::Prompt, Input::Previous, Input::All] {
                                        ui.selectable_value(&mut step.input, input, input.label());
                                    }
                                });
                        }
                        ui.add_enabled_ui(i > 0, |ui| {
                            if p::glyph_button(ui, "\u{e74a}", "Move up").clicked() {
                                move_to = Some((i, i - 1));
                            }
                        });
                        ui.add_enabled_ui(i + 1 < count, |ui| {
                            if p::glyph_button(ui, "\u{e74b}", "Move down").clicked() {
                                move_to = Some((i, i + 1));
                            }
                        });
                        if p::glyph_button(ui, "\u{e711}", "Remove this step").clicked() {
                            remove = Some(i);
                        }
                    });
                });
            });
        }
        if let Some(i) = remove {
            self.dialog = Some(Dialog::RemoveStep(self.workflow, i));
        } else if let Some((a, b)) = move_to {
            workflow.steps.swap(a, b);
        }
    }

    fn profiles(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        p::header(ui, "Profiles", |ui| {
            self.save_button(ui);
            if p::primary(ui, t, "Add to workflow").clicked() {
                let steps = &mut self.library.workflows[self.workflow].steps;
                if steps.len() < MAX_STEPS {
                    steps.push(Step {
                        profile: self.library.profiles[self.profile].id,
                        input: Input::Previous,
                    });
                    self.page = WORKFLOWS;
                } else {
                    self.shell.notice("This workflow has reached 12 steps.");
                }
            }
        });
        p::panel(ui, t, |ui| {
            ui.horizontal_wrapped(|ui| {
                ComboBox::from_id_salt("pick_profile")
                    .width(235.)
                    .selected_text(self.library.profiles[self.profile].title())
                    .truncate()
                    .show_ui(ui, |ui| {
                        for (i, profile) in self.library.profiles.iter().enumerate() {
                            ui.selectable_value(&mut self.profile, i, profile.title());
                        }
                    });
                let new = ui.button("New").clicked();
                let copy = ui.button("Duplicate").clicked();
                if new || copy {
                    match self.library.add_profile(copy.then_some(self.profile)) {
                        Ok(i) => {
                            self.profile = i;
                            self.focus_name = true;
                        }
                        Err(e) => self.shell.notice(e),
                    }
                }
                let id = self.library.profiles[self.profile].id;
                let can_remove = self.library.profiles.len() > 1 && self.library.uses(id) == 0;
                if ui
                    .add_enabled(can_remove, Button::new("Delete"))
                    .on_disabled_hover_text(
                        "Keep at least one profile. Remove all linked steps before deleting.",
                    )
                    .clicked()
                {
                    self.dialog = Some(Dialog::DeleteProfile(self.profile));
                }
            });
            let count = self.library.uses(self.library.profiles[self.profile].id);
            ui.label(p::small(t, format!("Used by {count} workflows. Changes affect all linked steps. Duplicate for an independent role.")));
        });
        let profile = &mut self.library.profiles[self.profile];
        ui.push_id(("edit", profile.id), |ui| {
            p::panel(ui, t, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Profile name");
                    name_field(ui, &mut profile.name, &mut self.focus_name);
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label("Model");
                    model_picker(
                        ui,
                        "override",
                        &self.catalog,
                        &mut profile.model,
                        "Use default model",
                    );
                    if ui.button("Local models").clicked() {
                        self.page = MODELS;
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(p::section("Role instructions"));
                    ui.label(p::small(
                        t,
                        format!("{} / {INSTRUCTIONS}", profile.instructions.chars().count()),
                    ));
                });
                multiline(
                    ui,
                    "instructions",
                    &mut profile.instructions,
                    "Describe what this role should do, its constraints and expected output.",
                    INSTRUCTIONS,
                    8,
                );
                ui.label(p::small(
                    t,
                    format!(
                        "Text only. Add to workflow appends to “{}”.",
                        self.library.workflows[self.workflow].title()
                    ),
                ));
            });
        });
    }

    fn results(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let busy = self.job.is_some();
        p::header(ui, "Results", |ui| {
            if ui.button("Workbench").clicked() {
                self.page = RUN;
            }
            if self.run.is_some()
                && ui
                    .add_enabled(!busy, Button::new("Clear results"))
                    .clicked()
            {
                self.dialog = Some(Dialog::ClearResults);
            }
        });
        let Some(run) = &mut self.run else {
            p::empty(
                ui,
                t,
                "\u{e8a5}",
                "No results in this session",
                "Select a workflow, write your prompt and approve a run on the Workbench.",
            );
            return;
        };
        let done = run.outputs.len();
        let total = run.plan.steps.len();
        p::panel(ui, t, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(p::section(run.plan.name.clone()));
                p::badge(ui, t, &format!("{done} / {total} complete"));
            });
            p::meter(ui, t, done as f32 / total as f32, t.accent);
            if let Some(error) = &run.error {
                ui.colored_label(t.warning, format!("Step {}: {error}", done + 1));
            } else if done < total {
                let step = &run.plan.steps[done];
                ui.label(p::small(
                    t,
                    format!("Waiting for {}  ·  {}", step.profile.name, step.model.name),
                ));
            }
            ui.horizontal_wrapped(|ui| {
                let retry = run.error.is_some();
                if ui
                    .add_enabled(
                        !busy,
                        Button::new(if retry {
                            "Review retry"
                        } else {
                            "Review rerun"
                        }),
                    )
                    .clicked()
                {
                    self.dialog = Some(Dialog::Review(
                        run.plan.clone(),
                        if retry { run.outputs.clone() } else { vec![] },
                    ));
                }
                if ui
                    .add_enabled(
                        done > 0 && self.exporting.is_none(),
                        Button::new("Export transcript…"),
                    )
                    .on_hover_text("Save the prompt and all completed outputs as plain text")
                    .clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .set_file_name("Workflow.txt")
                        .add_filter("Text", &["txt"])
                        .save_file()
                {
                    match export_async(path, run.plan.transcript(&run.outputs)) {
                        Ok(rx) => self.exporting = Some(rx),
                        Err(e) => self.shell.notice(e),
                    }
                }
            });
            ui.collapsing("Approved prompt & sequence", |ui| {
                approved(ui, t, &run.plan, 0)
            });
        });
        if done == 0 {
            ui.label(p::small(
                t,
                "Step text appears here after each complete response.",
            ));
            return;
        }
        p::panel(ui, t, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Step");
                for (i, step) in run.plan.steps.iter().take(done).enumerate() {
                    ui.selectable_value(
                        &mut run.selected,
                        i,
                        format!("{} · {}", i + 1, compact(&step.profile.name, 20)),
                    );
                }
            });
            let text = &run.outputs[run.selected];
            let step = &run.plan.steps[run.selected];
            ui.horizontal_wrapped(|ui| {
                if p::primary(ui, t, "Copy output").clicked() {
                    ui.ctx().copy_text(text.clone());
                    self.shell.notice("Step output copied.");
                }
                ui.label(p::small(
                    t,
                    format!("{}  ·  {}", step.model.name, step.input.label()),
                ));
            });
            ui.separator();
            ui.add(Label::new(text).wrap().selectable(true));
        });
    }

    fn models(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        p::header(ui, "Local models", |ui| self.save_button(ui));
        p::panel(ui, t, |ui| {
            self.default_picker(ui);
            ui.separator();
            ui.label(p::section("Connect your own Ollama"));
            ui.label(format!(
                "1. Start Ollama separately on {ENDPOINT} with a locally installed GGUF chat model."
            ));
            ui.label("2. Check models, then select a default. Profiles may override the default.");
            ui.label("3. On Workbench, review and approve the exact run. Only the prompt, role instructions and routed text are sent.");
            ui.label(p::small(t, "No model downloads, cloud aliases, redirects, tools or commands. Use a trusted local installation with cloud disabled. The service may keep its own logs."));
        });
        if !self.catalog.models.is_empty() {
            ui.label(p::section("Installed at last check"));
            for model in &self.catalog.models {
                if p::item(
                    ui,
                    t,
                    &model.name,
                    &format!("{}  ·  Set as default", p::bytes(model.size)),
                    self.library.default_model == model.name,
                )
                .clicked()
                {
                    self.library.default_model.clone_from(&model.name);
                }
            }
        }
        ui.label(p::small(t, format!("Local setup: {}. Prompts and results are session-only. Check generated text before using it.", self.shell.dir.join(FILE).display())));
    }

    fn dialog(&mut self, ctx: &Context) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        let t = self.shell.t;
        let (title, action) = match &dialog {
            Dialog::Review(_, past) if !past.is_empty() => {
                ("Retry remaining steps?", "Approve retry")
            }
            Dialog::Review(..) => ("Review local run", "Approve & run"),
            Dialog::DeleteProfile(_) => ("Delete profile?", "Delete"),
            Dialog::DeleteWorkflow(_) => ("Delete workflow?", "Delete"),
            Dialog::RemoveStep(..) => ("Remove step?", "Remove"),
            Dialog::ClearPrompt => ("Clear your prompt?", "Clear"),
            Dialog::ClearResults => ("Clear this run?", "Clear"),
            Dialog::Close => (
                "Close Agent Suite?",
                if self.library == self.saved {
                    "Close"
                } else {
                    "Discard & close"
                },
            ),
        };
        let mut accept = false;
        let mut save = false;
        let close = p::dialog(ctx, t, title, |ui| {
            match &dialog {
                Dialog::Review(plan, past) => {
                    ui.label(p::small(t, format!("Only Ollama at {ENDPOINT}. Recheck each model, then send one text request per remaining step.")));
                    ScrollArea::vertical()
                        .max_height((ctx.content_rect().height() - 305.).max(120.))
                        .show(ui, |ui| {
                            approved(ui, t, plan, past.len());
                        });
                    if self.run.is_some() && past.is_empty() {
                        ui.colored_label(
                            t.warning,
                            "This replaces the last run. Export it first if needed.",
                        );
                    } else if !past.is_empty() {
                        ui.label("Keeps completed outputs and uses the previously approved setup.");
                    }
                }
                Dialog::DeleteProfile(i) => {
                    ui.label(format!(
                        "Remove {} from your library?",
                        self.library.profiles[*i].title()
                    ));
                }
                Dialog::DeleteWorkflow(i) => {
                    ui.label(format!(
                        "Remove “{}”? Linked profiles will remain.",
                        self.library.workflows[*i].title()
                    ));
                }
                Dialog::RemoveStep(w, i) => {
                    let workflow = &self.library.workflows[*w];
                    let profile = self.library.profile(workflow.steps[*i].profile);
                    ui.label(format!("Remove step {} ({}) from “{}”? The profile will remain. Review the routing of later steps.", i + 1, profile.title(), workflow.title()));
                }
                Dialog::ClearPrompt => {
                    ui.label("This will discard the prompt on your workbench.");
                }
                Dialog::ClearResults => {
                    ui.label("Outputs are not saved automatically. Export the transcript first if needed.");
                }
                Dialog::Close => {
                    if self.job.is_some() {
                        ui.colored_label(t.warning, "The current request will be stopped.");
                    }
                    if self.library != self.saved {
                        ui.label("Your setup has unsaved changes.");
                    }
                    ui.label("Prompts and results are not saved. Go back to export any text you want to keep.");
                }
            }
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                let cancel = ui.button("Go back").clicked();
                if matches!(dialog, Dialog::Close) && self.library != self.saved {
                    save = p::primary(ui, t, "Save setup & close").clicked();
                }
                accept = if matches!(dialog, Dialog::Review(..)) {
                    p::primary(ui, t, action).clicked()
                } else {
                    ui.button(action).clicked()
                };
                cancel || accept || save
            })
            .inner
        });
        if accept || (save && self.save()) {
            match dialog {
                Dialog::Review(plan, past) => self.start_run(plan, past),
                Dialog::DeleteProfile(i) => match self.library.remove_profile(i) {
                    Ok(()) => self.profile = i.min(self.library.profiles.len() - 1),
                    Err(e) => self.shell.notice(e),
                },
                Dialog::DeleteWorkflow(i) => {
                    self.library.workflows.remove(i);
                    self.workflow = i.min(self.library.workflows.len() - 1);
                }
                Dialog::RemoveStep(w, i) => {
                    self.library.workflows[w].steps.remove(i);
                }
                Dialog::ClearPrompt => self.prompt.clear(),
                Dialog::ClearResults => self.run = None,
                Dialog::Close => {
                    self.job = None;
                    self.closing = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        } else if !close {
            self.dialog = Some(dialog);
        }
    }
}

impl eframe::App for Studio {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.poll();
        if !self.closing && ctx.input(|i| i.viewport().close_requested()) {
            if self.exporting.is_some() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.shell
                    .notice("Wait for the transcript export to finish before closing.");
            } else if self.library != self.saved
                || self.run.is_some()
                || self.job.is_some()
                || !self.prompt.is_empty()
            {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.dialog = Some(Dialog::Close);
            }
        }
        if self.dialog.is_none() {
            if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::S)) {
                self.save();
            }
            if self.page == RUN && ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Enter)) {
                self.review();
            }
            if let Some(job) = &self.job
                && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
            {
                job.client.stop();
            }
        }
        self.shell.nav(
            ctx,
            &mut self.page,
            &[
                ("\u{e768}", "Workbench"),
                ("\u{e8fd}", "Workflows"),
                ("\u{e77b}", "Profiles"),
                ("\u{e8a5}", "Results"),
                ("\u{e968}", "Local models"),
            ],
            "Ctrl+S   Save setup\nCtrl+Enter   Review\nEsc   Stop",
        );
        let t = self.shell.t;
        p::body(t).show(ctx, |ui| {
            self.activity(ui);
            ScrollArea::vertical().id_salt(("page", self.page)).auto_shrink([false,false]).show(ui, |ui| {
                if let Some(error) = &self.read_error {
                    ui.colored_label(t.warning, format!("Setup not loaded: {error} Using editable presets. Move {} aside to enable saving.", self.shell.dir.join(FILE).display()));
                }
                if self.page != RUN { self.review_error = None; }
                match self.page {
                    RUN => self.workbench(ui),
                    WORKFLOWS => self.workflows(ui),
                    PROFILES => self.profiles(ui),
                    RESULTS => self.results(ui),
                    _ => self.models(ui),
                }
            });
        });
        self.dialog(ctx);
        if self.job.is_some() || self.exporting.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        self.shell.finish(ctx);
    }
}

fn compact(text: &str, length: usize) -> String {
    if text.chars().count() > length {
        format!("{}…", text.chars().take(length).collect::<String>())
    } else if text.trim().is_empty() {
        "Untitled".into()
    } else {
        text.to_owned()
    }
}

fn model_picker(ui: &mut Ui, id: &str, catalog: &Catalog, name: &mut String, empty: &str) -> bool {
    let before = name.clone();
    let text = if name.is_empty() {
        empty
    } else {
        name.as_str()
    };
    ComboBox::from_id_salt(id)
        .width(240.)
        .selected_text(text)
        .truncate()
        .show_ui(ui, |ui| {
            ui.selectable_value(name, String::new(), empty);
            for model in &catalog.models {
                ui.selectable_value(name, model.name.clone(), &model.name);
            }
        });
    before != *name
}

fn name_field(ui: &mut Ui, value: &mut String, focus: &mut bool) {
    let field = ui.add(
        TextEdit::singleline(value)
            .desired_width(f32::INFINITY)
            .char_limit(NAME)
            .margin(8),
    );
    if std::mem::take(focus) {
        field.request_focus();
    }
}

fn multiline(
    ui: &mut Ui,
    id: &str,
    text: &mut String,
    hint: &str,
    limit: usize,
    rows: usize,
) -> Response {
    let field = ScrollArea::vertical()
        .id_salt(id)
        .max_height(230.)
        .show(ui, |ui| {
            ui.add(
                TextEdit::multiline(text)
                    .hint_text(hint)
                    .char_limit(limit)
                    .desired_rows(rows)
                    .desired_width(f32::INFINITY)
                    .margin(10),
            )
        })
        .inner;
    if text.chars().count() == limit {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            "Character limit reached. Check for truncated text before continuing.",
        );
    }
    field
}

fn approved(ui: &mut Ui, t: Palette, plan: &Plan, done: usize) {
    ui.label(p::section(plan.name.clone()));
    ui.add(Label::new(&plan.prompt).wrap());
    for (i, step) in plan.steps.iter().enumerate() {
        ui.separator();
        let state = if i < done {
            "Already complete"
        } else {
            step.input.label()
        };
        ui.label(RichText::new(format!("{}. {}  ·  {state}", i + 1, step.profile.name)).strong());
        ui.label(p::small(t, &step.model.name));
        ui.push_id(i, |ui| {
            ui.collapsing("Role instructions", |ui| {
                ui.add(Label::new(&step.profile.instructions).wrap())
            })
        });
    }
}

fn export_async(path: PathBuf, text: String) -> Result<Receiver<Result<(), String>>, String> {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("export-text".into())
        .spawn(move || {
            let _ = tx.send(export(&path, &text));
        })
        .map_err(|e| format!("Cannot start export: {e}"))?;
    Ok(rx)
}

fn export(path: &Path, text: &str) -> Result<(), String> {
    if matches!(path.components().next(), Some(Component::Prefix(p)) if !matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        || path
            .file_name()
            .is_some_and(|s| s.to_string_lossy().contains(':'))
    {
        return Err("Choose a local file on a Windows drive.".into());
    }
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("txt"))
    {
        return Err("Choose a filename ending in .txt.".into());
    }

    let pending = path.with_added_extension(format!("{}-writing", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&pending)
        .map_err(|e| format!("Could not start export: {e}"))?;
    let write = file
        .write_all(text.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    write
        .and_then(|()| fs::rename(&pending, path))
        .map_err(|e| {
            let _ = fs::remove_file(&pending);
            format!("Could not save transcript: {e}")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_export_preserves_text_and_never_truncates_on_failure() {
        let path = PathBuf::from("src").join(format!(".transcript-{}.txt", std::process::id()));
        assert!(export(&path.with_extension("exe"), "not executable").is_err());
        let text = "Draft → review\n\nNo command is run.";
        let rx = export_async(path.clone(), text.to_owned()).unwrap();
        rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
        let occupied = path.with_added_extension(format!("{}-writing", std::process::id()));
        fs::write(&occupied, "occupied").unwrap();
        assert!(export(&path, "second output").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        assert_eq!(fs::read_to_string(&occupied).unwrap(), "occupied");
        fs::remove_file(occupied).unwrap();
        fs::remove_file(path).unwrap();
    }
}
