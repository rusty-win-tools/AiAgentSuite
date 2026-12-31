use crate::{
    export_text,
    ollama::{Catalog, Client},
    workflow::{Library, Plan, checked},
};
use anyhow::{Context, Error, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    path::{Component, Path, PathBuf, Prefix},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::Instant,
};

pub struct Studio {
    path: PathBuf,
    saved: Option<Library>,
    catalog: Catalog,
    review: Option<Run>,
    serial: u64,
    run: Option<Run>,
    job: Option<Job<Event>>,
    check: Option<Job<Result<Catalog, String>>>,
}

#[derive(Clone)]
struct Run {
    approval: u64,
    plan: Plan,
    outputs: Vec<String>,
    error: Option<String>,
    elapsed: u64,
}

enum Event {
    Output(String),
    End(Result<(), String>),
}

struct Job<T> {
    client: Client,
    events: Receiver<T>,
    started: Instant,
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.client.stop();
    }
}

impl Studio {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            saved: None,
            catalog: Catalog::default(),
            review: None,
            serial: 0,
            run: None,
            job: None,
            check: None,
        }
    }

    pub fn handle(&mut self, request: &Value) -> Result<Value> {
        match request["op"].as_str().unwrap_or_default() {
            "open" => {
                let (library, warning) = match Library::load(&self.path) {
                    Ok(library) => {
                        self.saved = Some(library.clone());
                        (library, None)
                    }
                    Err(error) => {
                        self.saved = None;
                        (
                            Library::default(),
                            Some(format!(
                                "Library could not be loaded and is protected. Back it up and move it aside before saving. {error}"
                            )),
                        )
                    }
                };
                Ok(json!({"library": library, "warning": warning}))
            }
            "save" => {
                let library = checked(&request["library"])?;
                if let Some(saved) = &self.saved {
                    ensure!(
                        &Library::load(&self.path).map_err(Error::msg)? == saved,
                        "Another window changed your library. Reopen before saving."
                    );
                }
                library
                    .save(&self.path, self.saved.is_none())
                    .map_err(Error::msg)?;
                self.saved = Some(library);
                Ok(Value::Null)
            }
            "models" => {
                self.start_check(Client::default())?;
                Ok(Value::Null)
            }
            "catalog" => self.check_status(),
            "review" | "retry" => self.prepare(request),
            "dismiss" => {
                self.review = None;
                Ok(Value::Null)
            }
            "approve" => {
                let serial = request["review"]
                    .as_u64()
                    .context("Review the run first.")?;
                self.start(serial, Client::default())?;
                self.status(0)
            }
            "status" => self.status(request["received"].as_u64().unwrap_or_default() as usize),
            "stop" => {
                if let Some(job) = &self.job {
                    job.client.stop();
                }
                if let Some(check) = &self.check {
                    check.client.stop();
                }
                Ok(Value::Null)
            }
            "export" => {
                let run = self.run.as_ref().context("No run to export.")?;
                let path = Path::new(request["path"].as_str().context("Choose a text file.")?);
                ensure!(
                    path.is_absolute()
                        && matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
                        && !path
                            .components()
                            .skip(1)
                            .any(|c| c.as_os_str().to_string_lossy().contains(':'))
                        && path
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("txt")),
                    "Choose a .txt file on a local drive."
                );
                let count: usize = serde_json::from_value(request["completed"].clone())?;
                ensure!(
                    request["review"] == run.approval && (1..=run.outputs.len()).contains(&count),
                    "Review the completed outputs before exporting."
                );
                export_text(path, &run.plan.transcript(&run.outputs[..count]))
                    .context("Choose a new filename. Existing files are never replaced.")?;
                Ok(Value::Null)
            }
            "clear" => {
                ensure!(self.job.is_none(), "Stop the active run first.");
                self.run = None;
                self.review = None;
                Ok(Value::Null)
            }
            _ => bail!("Unknown studio action."),
        }
    }

    fn start_check(&mut self, client: Client) -> Result<()> {
        ensure!(
            self.job.is_none() && self.check.is_none(),
            "Finish the current request first."
        );
        self.review = None;
        self.catalog = Catalog::default();
        let worker = client.clone();
        let (sender, events) = mpsc::channel();
        thread::Builder::new()
            .name("local-models".into())
            .spawn(move || {
                let _ = sender.send(worker.list());
            })?;
        self.check = Some(Job {
            client,
            events,
            started: Instant::now(),
        });
        Ok(())
    }

    fn check_status(&mut self) -> Result<Value> {
        let check = self.check.as_ref().context("No model check in progress.")?;
        let result = match check.events.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => {
                return Ok(json!({"pending":true,"seconds":check.started.elapsed().as_secs()}));
            }
            Err(TryRecvError::Disconnected) => Err("The local model check was interrupted.".into()),
        };
        let stopped = check.client.stopped();
        self.check = None;
        ensure!(!stopped, "Stopped checking local models.");
        self.catalog = result.map_err(Error::msg)?;
        let models: Vec<_> = self
            .catalog
            .models
            .iter()
            .map(|m| json!({"name":m.name, "bytes":m.size}))
            .collect();
        Ok(json!({"pending":false,"models":models,"skipped":self.catalog.skipped}))
    }

    fn prepare(&mut self, request: &Value) -> Result<Value> {
        ensure!(
            self.job.is_none() && self.check.is_none(),
            "Finish the current request first."
        );
        self.review = None;
        let run = if request["op"] == "retry" {
            let mut prior = self.run.clone().context("No run to retry.")?;
            if prior.outputs.len() == prior.plan.steps.len() {
                prior.outputs.clear();
            }
            prior.error = None;
            prior.elapsed = 0;
            prior
        } else {
            let library = checked(&request["library"])?;
            let index = request["index"].as_u64().context("Choose a workflow.")? as usize;
            ensure!(index < library.workflows.len(), "Choose a workflow.");
            let prompt = request["prompt"].as_str().context("Enter a prompt.")?;
            let plan = library
                .plan(index, prompt, &self.catalog)
                .map_err(Error::msg)?;
            Run {
                approval: 0,
                plan,
                outputs: vec![],
                error: None,
                elapsed: 0,
            }
        };
        self.serial += 1;
        let steps: Vec<_> = run
            .plan
            .steps
            .iter()
            .map(|step| {
                json!({
                    "role": step.profile.name, "instructions": step.profile.instructions,
                    "model": step.model.name, "input": step.input.label(),
                })
            })
            .collect();
        let review = json!({
            "review": self.serial, "name": run.plan.name, "prompt": run.plan.prompt,
            "steps": steps, "done": run.outputs.len(), "retained": run.outputs
        });
        self.review = Some(run);
        Ok(review)
    }

    fn start(&mut self, serial: u64, client: Client) -> Result<()> {
        ensure!(
            self.job.is_none() && self.check.is_none() && self.serial == serial,
            "Review this run again."
        );
        let mut run = self
            .review
            .take()
            .context("Review this run before approval.")?;
        run.approval = serial;
        let plan = run.plan.clone();
        let past = run.outputs.clone();
        let worker = client.clone();
        let (sender, events) = mpsc::channel();
        thread::Builder::new()
            .name("local-workflow".into())
            .spawn(move || {
                let result = plan.execute(&worker, past, |text| {
                    if sender.send(Event::Output(text)).is_err() {
                        worker.stop();
                    }
                });
                let _ = sender.send(Event::End(result));
            })?;
        self.run = Some(run);
        self.job = Some(Job {
            client,
            events,
            started: Instant::now(),
        });
        Ok(())
    }

    fn status(&mut self, received: usize) -> Result<Value> {
        let run = self.run.as_mut().context("No run to inspect.")?;
        while let Some(job) = &self.job {
            run.elapsed = job.started.elapsed().as_secs();
            match job.events.try_recv() {
                Ok(Event::Output(text)) => run.outputs.push(text),
                Err(TryRecvError::Empty) => break,
                end => {
                    run.error = match end {
                        Ok(Event::End(result)) => result.err(),
                        _ => Some("Local worker ended unexpectedly. Review a retry.".into()),
                    };
                    self.job = None;
                }
            }
        }
        Ok(json!({
            "running": self.job.is_some(), "error": run.error, "seconds": run.elapsed,
            "outputs": run.outputs.get(received..).unwrap_or_default()
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ollama::fixture::{NAME, answer, catalog, server, tags};
    use std::{fs, time::Duration};

    fn finish(studio: &mut Studio) -> Value {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let status = studio.status(0).unwrap();
            if status["running"] == false {
                return status;
            }
            assert!(Instant::now() < until);
            thread::yield_now();
        }
    }

    #[test]
    fn a_stopped_model_check_cannot_publish_late_results_or_start_a_run() {
        let mut studio = Studio::new(PathBuf::new());
        let (send, events) = mpsc::channel();
        studio.check = Some(Job {
            client: Client::default(),
            events,
            started: Instant::now(),
        });
        assert_eq!(studio.check_status().unwrap()["pending"], true);
        assert!(studio.start_check(Client::default()).is_err());
        studio.handle(&json!({"op":"stop"})).unwrap();
        send.send(Ok(catalog())).unwrap();
        assert!(studio.check_status().is_err());
        assert!(studio.catalog.models.is_empty());
        let (client, log) = server(vec![tags()]);
        studio.start_check(client).unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let status = studio.check_status().unwrap();
            if status["pending"] == false {
                assert_eq!(status["models"][0]["name"], NAME);
                break;
            }
            assert!(Instant::now() < until);
            thread::yield_now();
        }
        assert!(log.finish().is_empty());
    }

    #[test]
    fn only_the_latest_review_runs_and_retry_preserves_completed_steps() {
        let mut studio = Studio::new(PathBuf::new());
        studio.catalog = catalog();
        let mut library = Library::default();
        library.default_model = NAME.into();
        let request = json!({"op":"review", "library": library, "prompt":"A task", "index":1});
        studio.handle(&request).unwrap();
        let review = studio.handle(&request).unwrap();
        assert_eq!(review["steps"][0]["input"], "Prompt only");
        let (client, log) = server(vec![
            tags(),
            answer("notes"),
            tags(),
            json!({"error":"failed"}),
        ]);
        assert!(studio.start(1, client.clone()).is_err());
        studio.start(2, client).unwrap();
        let partial = finish(&mut studio);
        assert!(partial["error"].as_str().unwrap().contains("failed"));
        assert_eq!(partial["outputs"], json!(["notes"]));
        assert_eq!(log.finish().len(), 2);
        let retry = studio.handle(&json!({"op":"retry"})).unwrap();
        assert_eq!(retry["done"], 1);
        assert_eq!(retry["retained"], json!(["notes"]));
        let (client, log) = server(vec![tags(), answer("follow-up")]);
        studio.start(3, client).unwrap();
        assert_eq!(
            finish(&mut studio)["outputs"],
            json!(["notes", "follow-up"])
        );
        assert_eq!(studio.status(1).unwrap()["outputs"], json!(["follow-up"]));
        assert_eq!(log.finish().len(), 1);
        assert!(studio.start(3, Client::default()).is_err());
        let rerun = studio.handle(&json!({"op":"retry"})).unwrap();
        assert_eq!(rerun["retained"], json!([]));
        studio.handle(&json!({"op":"dismiss"})).unwrap();
        let path = std::path::absolute(
            PathBuf::from("src").join(format!(".partial-{}.txt", std::process::id())),
        )
        .unwrap();
        let mut export = json!({"op":"export","path":path,"review":2,"completed":1});
        assert!(studio.handle(&export).is_err());
        assert!(!path.exists());
        export["review"] = json!(3);
        studio.handle(&export).unwrap();
        let data = fs::read_to_string(&path).unwrap();
        assert!(data.contains("Partial run: 1 of 2") && !data.contains("\nfollow-up\n"));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn transcript_can_fill_the_picker_reservation_but_never_replace_an_export() {
        let path = PathBuf::from("src").join(format!(".transcript-{}.txt", std::process::id()));
        fs::File::create_new(&path).unwrap();
        export_text(&path, "Result → text").unwrap();
        assert!(export_text(&path, "Replacement").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "Result → text");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn invalid_links_and_out_of_band_edits_cannot_replace_the_saved_setup() {
        let path = PathBuf::from("src").join(format!(".studio-{}.json", std::process::id()));
        let mut studio = Studio::new(path.clone());
        let mut library = studio.handle(&json!({"op":"open"})).unwrap()["library"].clone();
        library["workflows"][0]["steps"][0]["profile"] = json!(200);
        assert!(
            studio
                .handle(&json!({"op":"save", "library":library}))
                .is_err()
        );
        assert!(!path.exists());
        library["workflows"][0]["steps"][0]["profile"] = json!(1);
        library["workflows"][0]["name"] = json!("Independent edit");
        studio
            .handle(&json!({"op":"save", "library":library}))
            .unwrap();
        Library::default().save(&path, false).unwrap();
        assert!(
            studio
                .handle(&json!({"op":"save", "library":library}))
                .is_err()
        );
        assert_eq!(Library::load(&path).unwrap(), Library::default());
        fs::remove_file(path).unwrap();
    }
}
