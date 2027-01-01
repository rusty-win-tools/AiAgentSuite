using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.System;

namespace RustyPreview;

internal sealed class SuiteLibrary
{
    public int Version { get; set; }
    public string DefaultModel { get; set; } = "";
    public List<SuiteRole> Profiles { get; set; } = [];
    public List<SuiteFlow> Workflows { get; set; } = [];
}

internal sealed class SuiteRole
{
    public int Id { get; set; }
    public string Name { get; set; } = "";
    public string Instructions { get; set; } = "";
    public string Model { get; set; } = "";
    public override string ToString() => $"{MainWindow.SuiteTitle(Name)}  ·  #{Id}";
}

internal sealed class SuiteFlow
{
    public string Name { get; set; } = "";
    public List<SuiteStep> Steps { get; set; } = [];
}

internal sealed record SuiteStep(int Profile, string Input);

public sealed partial class MainWindow
{
    private sealed record SetupEdit(JsonElement Library, int Flow, int Role, int Page, string Action, bool Redo = false);
    private static readonly JsonSerializerOptions SuiteJson = new() { PropertyNamingPolicy = JsonNamingPolicy.SnakeCaseLower };
    private static readonly string[] Routes = ["Prompt", "Previous", "All"];
    private static readonly string[] RouteNames = ["Prompt only", "Prompt + previous", "Prompt + all earlier"];
    private readonly Grid[] suitePages = [new(), new(), new(), new(), new()];
    private readonly List<Button> saveButtons = [];
    private readonly List<Button> historyButtons = [];
    private readonly List<(string Name, ulong Bytes)> localModels = [];
    private SuiteLibrary setup = new();
    private JsonElement savedSetup;
    private SetupEdit? setupHistory;
    private string? libraryWarning;
    private Task? opening;
    private int flowIndex, roleIndex, revision, savedRevision, activePage;
    private int focusStep = -1;
    private string prompt = "", modelNote = "No checks yet. Check models to select a local chat model.";
    private bool checking, saving, exporting, focusName;
    private SuiteFlow Flow => setup.Workflows[flowIndex];
    private SuiteRole Role => setup.Profiles[roleIndex];

    private void BuildPages()
    {
        CanClosePreviewAsync = ConfirmExitAsync;
        AddPage("Workbench", "\uE945", WithActivity(0), () => ShowSuiteAsync(0),
            RustyUi.Toolbar(SaveSetupButton(), ActionButton("Review run", () => ReviewAsync(false), true)));
        AddPage("Workflows", "\uE8FD", WithActivity(1), () => ShowSuiteAsync(1),
            RustyUi.Toolbar(SetupHistoryButton(), SaveSetupButton()));
        AddPage("Profiles", "\uE716", WithActivity(2), () => ShowSuiteAsync(2),
            RustyUi.Toolbar(SetupHistoryButton(), SaveSetupButton()));
        AddPage("Results", "\uE9D9", WithActivity(3), () => ShowSuiteAsync(3), Click("Workbench", () => GoTo(0)));
        AddPage("Local models", "\uE950", WithActivity(4), () => ShowSuiteAsync(4),
            RustyUi.Toolbar(SaveSetupButton(), ActionButton("Check models", CheckModelsAsync, true)));
        AddAccelerator(VirtualKey.S, VirtualKeyModifiers.Control, async () => await GuardAsync(SaveSetupAsync));
        AddAccelerator(VirtualKey.Enter, VirtualKeyModifiers.Control, async () =>
        {
            if (activePage == 0) await GuardAsync(() => ReviewAsync(false));
        });
        AddAccelerator(VirtualKey.Escape, VirtualKeyModifiers.None, async () =>
        {
            if (running || checking) await GuardAsync(StopAsync);
        });
        runTimer.Tick += async (_, _) =>
        {
            runTimer.Stop();
            await GuardAsync(PollAsync);
        };
    }

    private async Task<bool> ConfirmExitAsync()
    {
        if (reviewing || saving || exporting)
        {
            Notify("Wait for the current action to finish before closing.");
            return false;
        }
        bool changed = revision != savedRevision;
        if (!changed && !checking && !running && prompt.Length == 0 && approved.ValueKind == JsonValueKind.Undefined) return true;
        var dialog = new ContentDialog
        {
            XamlRoot = Root.XamlRoot, RequestedTheme = Root.RequestedTheme, Title = "Close Agent Suite?",
            Content = (changed ? "The library has unsaved edits. " : "") +
                (checking || running ? "The current request will stop. " : "") +
                "Prompts and results are session-only. Go back to export any text you want to keep.",
            PrimaryButtonText = changed ? "Save setup & close" : "Close",
            SecondaryButtonText = changed ? "Discard & close" : "",
            CloseButtonText = "Go back", DefaultButton = ContentDialogButton.Close
        };
        hostDialog = true;
        ContentDialogResult answer;
        try { answer = await dialog.ShowAsync(); }
        finally { hostDialog = false; }
        if (answer == ContentDialogResult.None) return false;
        if (!changed || answer == ContentDialogResult.Secondary) return true;
        await SaveSetupAsync();
        return revision == savedRevision;
    }

    private async Task ShowSuiteAsync(int page)
    {
        activePage = page;
        if (opening == null)
        {
            foreach (var panel in suitePages)
                panel.Children.Add(new ProgressRing { IsActive = true });
            opening = LoadSetupAsync();
        }
        try { await opening; }
        catch
        {
            opening = null;
            foreach (var panel in suitePages) panel.Children.Clear();
            throw;
        }
        RenderSuite(page);
    }

    private async Task LoadSetupAsync()
    {
        var data = await CallAsync(new { op = "open" });
        savedSetup = data.GetProperty("library");
        setup = savedSetup.Deserialize<SuiteLibrary>(SuiteJson)
            ?? throw new InvalidDataException("Could not open this library.");
        libraryWarning = data.GetProperty("warning").GetString();
        if (libraryWarning != null) Notify(libraryWarning, InfoBarSeverity.Warning);
    }

    private void RenderSuite(int page)
    {
        if (opening?.IsCompletedSuccessfully != true) return;
        var body = suitePages[page];
        body.Children.Clear();
        body.Children.Add(page switch
        {
            0 => Workbench(),
            1 => WorkflowEditor(),
            2 => ProfileEditor(),
            3 => Results(),
            _ => ModelShelf()
        });
    }

    private static StackPanel Stack(params UIElement[] items)
    {
        var stack = new StackPanel { Spacing = 12 };
        foreach (var item in items) stack.Children.Add(item);
        return stack;
    }

    private static StackPanel Tight(params UIElement[] items)
    {
        var stack = Stack(items);
        stack.Spacing = 4;
        return stack;
    }

    private static ScrollViewer Scroll(UIElement body) => new()
    {
        Content = body, VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
        HorizontalScrollMode = ScrollMode.Disabled, Padding = new(0, 0, 12, 8)
    };

    private static TextBlock SuiteLabel(string text)
    {
        var label = Label(text);
        label.TextWrapping = TextWrapping.Wrap;
        label.TextTrimming = TextTrimming.None;
        return label;
    }

    private static TextBlock Note(string text)
    {
        var label = Caption(text);
        label.TextWrapping = TextWrapping.Wrap;
        label.TextTrimming = TextTrimming.None;
        return label;
    }

    private static TextBlock Prose(string text) => new()
    {
        Text = text, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true
    };

    private Button Click(string text, Action action) => ActionButton(text, () =>
    {
        action();
        return Task.CompletedTask;
    });

    private Button SaveSetupButton()
    {
        var button = ActionButton("Save setup", SaveSetupAsync);
        saveButtons.Add(button);
        return button;
    }

    private SetupEdit CaptureSetup(string action) =>
        new(JsonSerializer.SerializeToElement(setup, SuiteJson), flowIndex, roleIndex, activePage, action);

    private Button SetupHistoryButton()
    {
        var button = Click("Undo", () =>
        {
            if (setupHistory is not { } previous || saving) return;
            var next = CaptureSetup(previous.Action) with { Redo = !previous.Redo };
            setup = previous.Library.Deserialize<SuiteLibrary>(SuiteJson) ?? throw new InvalidDataException("Cannot restore this library edit.");
            flowIndex = previous.Flow;
            roleIndex = previous.Role;
            Edited(next);
            if (JsonElement.DeepEquals(previous.Library, savedSetup)) MarkSetupSaved(revision, savedSetup);
            GoTo(previous.Page);
        });
        button.Visibility = Visibility.Collapsed;
        ToolTipService.SetToolTip(button, "Restore the previous library structure. Prompts, results and saved files are unaffected.");
        historyButtons.Add(button);
        return button;
    }

    private void Edited(SetupEdit? before = null)
    {
        setupHistory = before;
        foreach (var button in historyButtons)
        {
            button.Visibility = ShowIf(before != null);
            if (before != null) button.Content = $"{(before.Redo ? "Redo" : "Undo")} {before.Action}";
        }
        revision++;
        foreach (var button in saveButtons) button.Content = "Save setup *";
    }

    private void MarkSetupSaved(int saved, JsonElement document)
    {
        savedSetup = document;
        savedRevision = saved;
        if (saved == revision)
            foreach (var button in saveButtons) button.Content = "Save setup";
    }

    private async Task SaveSetupAsync()
    {
        if (opening?.IsCompletedSuccessfully != true || saving) return;
        int saved = revision;
        var library = JsonSerializer.SerializeToElement(setup, SuiteJson);
        saving = true;
        try { await CallAsync(new { op = "save", library }); }
        finally { saving = false; }
        libraryWarning = null;
        MarkSetupSaved(saved, library);
        if (saved != revision) return;
        Notify("Profiles, workflows and model choices saved locally. Prompts and results stay in memory.", InfoBarSeverity.Success);
    }

    internal static string SuiteTitle(string name) => string.IsNullOrWhiteSpace(name) ? "Untitled" : name.Trim();

    private static ComboBox Choose(string label, IEnumerable<string> names, int selected, Action<int> change)
    {
        var combo = new ComboBox
        {
            Header = label, HorizontalAlignment = HorizontalAlignment.Stretch, ItemsSource = names.ToArray(),
            SelectedIndex = selected, MaxDropDownHeight = 320
        };
        combo.SelectionChanged += (_, _) =>
        {
            if (combo.SelectedIndex >= 0) change(combo.SelectedIndex);
        };
        return combo;
    }

    private ComboBox ModelPicker(string model, bool useDefault, Action<string> change)
    {
        var names = localModels.Select(item => item.Name).ToList();
        bool unverified = model.Length > 0 && !names.Contains(model);
        if (unverified) names.Add(model);
        names.Insert(0, "");
        var labels = names.ToArray();
        labels[0] = useDefault ? "Use default" : "None selected";
        if (unverified) labels[^1] += "  ·  not verified";
        return Choose(useDefault ? "Model override" : "Default chat model", labels, names.IndexOf(model), i =>
        {
            if (model == names[i]) return;
            model = names[i];
            change(names[i]);
            Edited();
        });
    }

    private UIElement Workbench()
    {
        var steps = Stack();
        steps.Spacing = 6;
        var models = Note(ModelNote());
        var sequence = Label("");
        void ShowSteps()
        {
            steps.Children.Clear();
            sequence.Text = $"Sequence  ·  {Flow.Steps.Count}";
            if (Flow.Steps.Count == 0)
                steps.Children.Add(RustyUi.Empty("\uE8FD", "No steps", "Use Edit steps to link a profile to this workflow."));
            for (int i = 0; i < Flow.Steps.Count; i++)
            {
                var step = Flow.Steps[i];
                var role = setup.Profiles.Single(p => p.Id == step.Profile);
                string route = RouteNames[i == 0 ? 0 : Array.IndexOf(Routes, step.Input)];
                string title = $"{i + 1}. {SuiteTitle(role.Name)}";
                var detail = new Expander
                {
                    Header = Tight(SuiteLabel(title), Note(route)),
                    Content = Stack(Note(role.Model.Length == 0 ? "Uses the default model" : $"Model override: {role.Model}"),
                        Prose(role.Instructions), Click("Edit profile", () => { roleIndex = setup.Profiles.IndexOf(role); GoTo(2); })),
                    HorizontalAlignment = HorizontalAlignment.Stretch, HorizontalContentAlignment = HorizontalAlignment.Stretch
                };
                AutomationProperties.SetName(detail, $"{title}, {route}");
                steps.Children.Add(detail);
            }
        }
        var workflow = Choose("Workflow", setup.Workflows.Select(f => SuiteTitle(f.Name)), flowIndex, index =>
        {
            flowIndex = index;
            ShowSteps();
        });
        ShowSteps();
        var model = ModelPicker(setup.DefaultModel, false, value =>
        {
            setup.DefaultModel = value;
            models.Text = ModelNote();
        });
        var editor = new TextBox
        {
            AcceptsReturn = true, Text = prompt, PlaceholderText = "Describe a task, paste notes or share a draft to refine…",
            TextWrapping = TextWrapping.Wrap, MinHeight = 180
        };
        AutomationProperties.SetName(editor, "Your prompt");
        var count = LimitField(editor, 8000);
        editor.TextChanged += (_, _) =>
        {
            prompt = editor.Text.ReplaceLineEndings("\n");
        };
        var clear = ActionButton("Clear", async () =>
        {
            if (prompt.Length > 0 && await ConfirmAsync("Clear your prompt?", "This removes the text from Workbench.", "Clear"))
                editor.Text = "";
        });
        var check = ActionButton("Check models", CheckModelsAsync);
        check.IsEnabled = !checking;
        var settings = Card(Stack(RustyUi.Pair(workflow, model, 520), Row(new Grid(), models, check)));
        var compose = Card(Stack(Row(Heading("Your prompt"), count, clear), editor,
            Note("Session only. Ctrl+Enter opens review before any text goes to local Ollama.")));
        var inspect = Card(Stack(Row(sequence, new Grid(), Click("Edit steps", () => GoTo(1))), steps));
        var page = Scroll(Stack(settings, RustyUi.Pair(compose, inspect, 690, 1.5)));
        void FitEditor() => editor.Height = Math.Clamp(page.ActualHeight - settings.ActualHeight - 150, 180, 760);
        page.SizeChanged += (_, _) => FitEditor();
        settings.SizeChanged += (_, _) => FitEditor();
        return page;
    }

    private static TextBlock LimitField(TextBox field, int maximum)
    {
        var count = Note("");
        count.TextAlignment = TextAlignment.Right;
        count.VerticalAlignment = VerticalAlignment.Center;
        void Update()
        {
            int length = field.Text.ReplaceLineEndings("\n").EnumerateRunes().Count();
            count.Text = length < maximum ? $"{length:N0} / {maximum:N0}" : "At limit · check the ending";
        }
        field.BeforeTextChanging += (_, args) =>
        {
            if (args.NewText.Length <= maximum || args.NewText.ReplaceLineEndings("\n").EnumerateRunes().Count() <= maximum) return;
            args.Cancel = true;
            count.Text = $"Not applied · use at most {maximum:N0} characters";
        };
        field.TextChanged += (_, _) => Update();
        Update();
        return count;
    }

    private void FocusNewName(TextBox field)
    {
        if (!focusName) return;
        focusName = false;
        field.Loaded += (_, _) =>
        {
            field.Focus(FocusState.Programmatic);
            field.SelectAll();
        };
    }

    private void NewFlow(bool duplicate)
    {
        if (opening?.IsCompletedSuccessfully != true) return;
        if (setup.Workflows.Count >= 40) { Notify("Keep up to 40 workflows.", InfoBarSeverity.Warning); return; }
        var before = CaptureSetup(duplicate ? "duplicate" : "new workflow");
        setup.Workflows.Add(duplicate
            ? new SuiteFlow { Name = CopyName(Flow.Name), Steps = [.. Flow.Steps] }
            : new SuiteFlow { Name = "New workflow" });
        flowIndex = setup.Workflows.Count - 1;
        focusName = true;
        Edited(before);
        RenderSuite(1);
    }

    private static string CopyName(string name) => string.Concat(("Copy of " + name).EnumerateRunes().Take(48));

    private void NewRole(bool duplicate)
    {
        if (opening?.IsCompletedSuccessfully != true) return;
        if (setup.Profiles.Count >= 64) { Notify("Keep up to 64 profiles.", InfoBarSeverity.Warning); return; }
        var before = CaptureSetup(duplicate ? "duplicate" : "new profile");
        int id = Enumerable.Range(1, 65).First(n => setup.Profiles.All(p => p.Id != n));
        setup.Profiles.Add(duplicate
            ? new SuiteRole { Id = id, Name = CopyName(Role.Name), Instructions = Role.Instructions, Model = Role.Model }
            : new SuiteRole { Id = id, Name = $"Profile {id}" });
        roleIndex = setup.Profiles.Count - 1;
        focusName = true;
        Edited(before);
        RenderSuite(2);
    }

    private UIElement CatalogEditor(string name, IEnumerable<(string Name, string Details)> entries, int index,
        Action<bool> create, Action<int> select, Func<TextBlock, TextBlock, UIElement> edit)
    {
        const double breakpoint = 700;
        var list = new ListView
        {
            SelectionMode = ListViewSelectionMode.Single, ItemContainerStyle = StyleFor("ResultItem"), MaxHeight = 420
        };
        AutomationProperties.SetName(list, name);
        var labels = new List<(TextBlock Name, TextBlock Details)>();
        foreach (var entry in entries)
        {
            var title = new TextBlock { Text = entry.Name, TextWrapping = TextWrapping.Wrap };
            var details = Note(entry.Details);
            labels.Add((title, details));
            list.Items.Add(Tight(title, details));
        }
        UIElement EditCurrent() => edit(labels[index].Name, labels[index].Details);
        var editor = new Border { Child = EditCurrent() };
        list.SelectedIndex = index;
        list.SelectionChanged += (_, _) =>
        {
            if (list.SelectedIndex < 0 || list.SelectedIndex == index) return;
            index = list.SelectedIndex;
            select(index);
            editor.Child = EditCurrent();
        };
        list.Loaded += (_, _) => list.ScrollIntoView(list.SelectedItem);
        var tools = RustyUi.Toolbar(Click("New", () => create(false)), Click("Duplicate", () => create(true)));
        var library = Card(Stack(tools, list));
        library.VerticalAlignment = VerticalAlignment.Top;
        var pair = RustyUi.Pair(library, editor, breakpoint, .45);
        var page = Scroll(pair);
        void FitList() => list.MaxHeight = pair.ActualWidth < breakpoint ? 154 : Math.Max(210, page.ActualHeight - 94);
        page.SizeChanged += (_, _) => FitList();
        pair.SizeChanged += (_, _) => FitList();
        return page;
    }

    private UIElement WorkflowEditor() => CatalogEditor("Workflows",
        setup.Workflows.Select(f => (SuiteTitle(f.Name), f.Steps.Count == 1 ? "1 step" : $"{f.Steps.Count} steps")),
        flowIndex, NewFlow, index => flowIndex = index, WorkflowDetails);

    private UIElement WorkflowDetails(TextBlock label, TextBlock _)
    {
        var flow = Flow;
        var name = new TextBox { Header = "Workflow name", Text = flow.Name, MaxLength = 48 };
        FocusNewName(name);
        name.TextChanged += (_, _) =>
        {
            if (flow.Name == name.Text) return;
            flow.Name = name.Text;
            label.Text = SuiteTitle(flow.Name);
            Edited();
        };
        var delete = ActionButton("Delete workflow", async () =>
        {
            if (!await ConfirmAsync("Delete this workflow?", $"{SuiteTitle(flow.Name)} will be removed. Profiles are kept.", "Delete")) return;
            var before = CaptureSetup("deletion");
            setup.Workflows.Remove(flow);
            flowIndex = Math.Min(flowIndex, setup.Workflows.Count - 1);
            Edited(before);
            RenderSuite(1);
        });
        delete.IsEnabled = setup.Workflows.Count > 1;
        var add = Click("Add step", AppendRole);
        add.IsEnabled = flow.Steps.Count < 12;
        var steps = Stack(Card(Stack(name, RustyUi.Toolbar(Click("Use on Workbench", () => GoTo(0)),
            Click("Manage profiles", () => GoTo(2)), delete))),
            Row(Heading($"Steps  ·  {flow.Steps.Count} / 12"), new Grid(), add));
        if (flow.Steps.Count == 0)
            steps.Children.Add(RustyUi.Empty("\uE8FD", "Build a sequence", "Add the first step, then choose its linked profile."));
        else steps.Children.Add(Note("The first step receives only the prompt. Choose which earlier answers to include in later steps."));
        for (int i = 0; i < flow.Steps.Count; i++)
        {
            int index = i;
            var step = flow.Steps[i];
            void Move(int by)
            {
                var before = CaptureSetup("move");
                var current = flow.Steps[index];
                flow.Steps.RemoveAt(index);
                flow.Steps.Insert(index + by, current);
                focusStep = index + by;
                Edited(before);
                RenderSuite(1);
            }
            var up = IconButton("\uE70E", $"Move step {i + 1} up");
            var down = IconButton("\uE70D", $"Move step {i + 1} down");
            up.IsEnabled = i > 0;
            down.IsEnabled = i + 1 < flow.Steps.Count;
            up.Click += (_, _) => Move(-1);
            down.Click += (_, _) => Move(1);
            var remove = ActionButton("Remove", async () =>
            {
                var role = setup.Profiles.Single(p => p.Id == flow.Steps[index].Profile);
                if (!await ConfirmAsync($"Remove step {index + 1}?",
                    $"Remove {role} from “{SuiteTitle(flow.Name)}”? Keep the shared profile and review the routing of later steps.", "Remove")) return;
                var before = CaptureSetup("removal");
                flow.Steps.RemoveAt(index);
                focusStep = Math.Min(index, flow.Steps.Count - 1);
                Edited(before);
                RenderSuite(1);
            });
            var profile = Choose("Linked profile", setup.Profiles.Select(p => p.ToString()),
                setup.Profiles.FindIndex(p => p.Id == step.Profile), p =>
                {
                    if (flow.Steps[index].Profile == setup.Profiles[p].Id) return;
                    var before = CaptureSetup("link");
                    flow.Steps[index] = flow.Steps[index] with { Profile = setup.Profiles[p].Id };
                    Edited(before);
                });
            var input = Choose("Input", RouteNames, i == 0 ? 0 : Array.IndexOf(Routes, step.Input), r =>
            {
                if (index == 0 || flow.Steps[index].Input == Routes[r]) return;
                var before = CaptureSetup("routing");
                flow.Steps[index] = flow.Steps[index] with { Input = Routes[r] };
                Edited(before);
            });
            input.IsEnabled = i != 0;
            var card = Card(Stack(Row(RustyUi.Badge($"Step {i + 1}"), RustyUi.Toolbar(up, down), remove),
                RustyUi.Pair(profile, input, 415, 1.15)));
            if (focusStep == index)
            {
                focusStep = -1;
                card.Loaded += (_, _) => { profile.Focus(FocusState.Programmatic); card.StartBringIntoView(); };
            }
            steps.Children.Add(card);
        }
        return steps;
    }

    private void AppendRole()
    {
        if (Flow.Steps.Count == 12) { Notify("This workflow already has 12 steps."); return; }
        var before = CaptureSetup("addition");
        focusStep = Flow.Steps.Count;
        Flow.Steps.Add(new(Role.Id, "Previous"));
        Edited(before);
        if (activePage == 1) RenderSuite(1);
        else GoTo(1);
    }

    private UIElement ProfileEditor() => CatalogEditor("Shared profiles",
        setup.Profiles.Select(p => (p.ToString(), p.Model.Length == 0 ? "Default model" : p.Model)),
        roleIndex, NewRole, index => roleIndex = index, ProfileDetails);

    private UIElement ProfileDetails(TextBlock label, TextBlock modelLabel)
    {
        var role = Role;
        var name = new TextBox { Header = "Profile name", Text = role.Name, MaxLength = 48 };
        FocusNewName(name);
        name.TextChanged += (_, _) =>
        {
            if (role.Name == name.Text) return;
            role.Name = name.Text;
            label.Text = role.ToString();
            Edited();
        };
        var instructions = new TextBox
        {
            Header = "Role instructions", AcceptsReturn = true, TextWrapping = TextWrapping.Wrap, MinHeight = 200,
            MaxHeight = 360, Text = role.Instructions, PlaceholderText = "Describe this role's task and constraints…"
        };
        var count = LimitField(instructions, 4000);
        instructions.TextChanged += (_, _) =>
        {
            string value = instructions.Text.ReplaceLineEndings("\n");
            if (role.Instructions.ReplaceLineEndings("\n") == value) return;
            role.Instructions = value;
            Edited();
        };
        var links = setup.Workflows.Where(f => f.Steps.Any(s => s.Profile == role.Id)).ToArray();
        var delete = ActionButton("Delete profile", async () =>
        {
            if (!await ConfirmAsync("Delete this profile?", role.ToString(), "Delete")) return;
            var before = CaptureSetup("deletion");
            setup.Profiles.Remove(role);
            roleIndex = Math.Min(roleIndex, setup.Profiles.Count - 1);
            Edited(before);
            RenderSuite(2);
        });
        delete.IsEnabled = setup.Profiles.Count > 1 && links.Length == 0;
        var append = Click("Add to workflow", AppendRole);
        append.IsEnabled = Flow.Steps.Count < 12;
        var usage = Stack(Row(Label($"Linked workflows  ·  {links.Length}"), new Grid(), delete),
            Note(links.Length > 0 ? "Changes apply to every linked step. Duplicate for independent instructions." : "No workflows use this profile."));
        if (links.Length > 0)
            usage.Children.Add(RustyUi.Tiles(links.Select(linked =>
            {
                string title = SuiteTitle(linked.Name);
                var link = Click(title, () => { flowIndex = setup.Workflows.IndexOf(linked); GoTo(1); });
                link.Content = new TextBlock { Text = title, TextWrapping = TextWrapping.Wrap };
                link.HorizontalAlignment = HorizontalAlignment.Stretch;
                AutomationProperties.SetName(link, $"Open workflow {title}");
                return link;
            }), 180, 3));
        if (!delete.IsEnabled) usage.Children.Add(Note("Keep one profile. Remove its linked steps before deleting it."));
        var model = ModelPicker(role.Model, true, value =>
        {
            role.Model = value;
            modelLabel.Text = value.Length == 0 ? "Default model" : value;
        });
        return Stack(Card(Stack(RustyUi.Pair(name, model, 430), instructions,
            Row(new Grid(), Note("Setup is saved unencrypted. Do not enter secrets."), count),
            RustyUi.Toolbar(append, Click("Local models", () => GoTo(4))),
            Note($"Appends to “{SuiteTitle(Flow.Name)}” ({Flow.Steps.Count}/12)."))), Card(usage));
    }

    private string ModelNote() => localModels.Count > 0 && setup.DefaultModel.Length > 0 &&
        localModels.All(m => m.Name != setup.DefaultModel)
        ? "Saved default not installed. Choose a verified model or use per-profile overrides." : modelNote;

    private async Task CheckModelsAsync()
    {
        if (checking || reviewing || opening?.IsCompletedSuccessfully != true) return;
        if (running) { Notify("Stop the active run before checking models."); return; }
        checking = true;
        stopping = false;
        localModels.Clear();
        modelNote = "Checking local Ollama…";
        UpdateActivity();
        RenderSuite(activePage);
        try
        {
            await CallAsync(new { op = "models" });
            if (!hostClosing) runTimer.Start();
        }
        catch
        {
            checking = false;
            modelNote = "Could not start the model check.";
            FinishModelCheck();
            throw;
        }
    }

    private async Task PollModelsAsync()
    {
        try
        {
            var catalog = await CallAsync(new { op = "catalog" });
            if (catalog.GetProperty("pending").GetBoolean())
            {
                modelNote = $"Checking local Ollama…  ·  {catalog.GetProperty("seconds")} s";
                UpdateActivity();
                if (!hostClosing) runTimer.Start();
                return;
            }
            checking = false;
            foreach (var model in catalog.GetProperty("models").EnumerateArray())
                localModels.Add((model.GetProperty("name").GetString() ?? "", model.GetProperty("bytes").GetUInt64()));
            modelNote = $"{localModels.Count} local GGUF models  ·  {catalog.GetProperty("skipped")} ineligible entries hidden.";
        }
        catch
        {
            checking = false;
            modelNote = stopping ? "Check stopped. Check again when ready." : "Model check failed. Start local Ollama and try again.";
            if (stopping) return;
            throw;
        }
        finally
        {
            if (!checking) FinishModelCheck();
        }
    }

    private void FinishModelCheck()
    {
        UpdateActivity();
        if (activePage is 0 or 2 or 4) RenderSuite(activePage);
        else Notify(modelNote);
    }

    private UIElement ModelShelf()
    {
        var status = Note(ModelNote());
        var choices = new List<(string Name, Button Button)>();
        void UpdateDefault(string value)
        {
            setup.DefaultModel = value;
            status.Text = ModelNote();
            foreach (var (name, button) in choices)
            {
                bool current = name == value;
                button.Content = current ? "Default" : "Use";
                button.IsEnabled = !current;
                AutomationProperties.SetName(button, current ? $"{name} is the default" : $"Set {name} as default");
            }
        }
        var picker = ModelPicker(setup.DefaultModel, false, UpdateDefault);
        var service = Tight(SuiteLabel("Ollama  ·  127.0.0.1:11434"),
            Note("Start a trusted local service separately. Disable cloud features. Checks only read installed model metadata. No downloads or cloud fallback."));
        var catalog = Stack(Card(RustyUi.Pair(Tight(picker, status), service, 630)));
        if (libraryWarning != null)
            catalog.Children.Add(new InfoBar { IsOpen = true, IsClosable = false, Severity = InfoBarSeverity.Warning, Message = libraryWarning });
        if (localModels.Count > 0)
        {
            static Grid Line(FrameworkElement name, FrameworkElement size, FrameworkElement action) =>
                RustyUi.Cells((name, 3.2), (size, 1.1), (action, 1.2));
            var table = Stack(Line(RustyUi.Cell("Installed model", muted: true), RustyUi.Cell("MiB", true, true),
                RustyUi.Cell("Chat", muted: true)));
            for (int i = 0; i < localModels.Count; i++)
            {
                int pickerIndex = i + 1;
                var model = localModels[i];
                var choose = new Button();
                choose.Click += (_, _) => picker.SelectedIndex = pickerIndex;
                choices.Add((model.Name, choose));
                table.Children.Add(Line(Prose(model.Name), RustyUi.Cell($"{model.Bytes / 1048576.0:N0}", true), choose));
            }
            UpdateDefault(setup.DefaultModel);
            catalog.Children.Add(Card(table));
        }
        else if (!checking)
            catalog.Children.Add(RustyUi.Empty("\uE950", "No local models listed",
                "Start Ollama with an installed local GGUF chat model, then select Check models."));
        catalog.Children.Add(Note(@"Setup: %LOCALAPPDATA%\Rusty\AiAgentSuite.WinUI\library.json  ·  Unencrypted. Prompts and results stay in memory. Ollama may keep its own logs."));
        return Scroll(catalog);
    }
}
