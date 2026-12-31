using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.ApplicationModel.DataTransfer;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly DispatcherTimer runTimer = new() { Interval = TimeSpan.FromMilliseconds(500) };
    private readonly List<string> outputs = [];
    private JsonElement approved;
    private readonly List<(Grid Banner, TextBlock Message, Button Results, Button Stop)> activity = [];
    private bool running, reviewing, stopping;
    private int outputIndex;
    private string? runError;
    private string progressText = "";
    private TextBlock? progressLabel;

    private Grid WithActivity(int page)
    {
        var message = Note("");
        var results = Click("View results", () => GoTo(3));
        var stop = ActionButton("Stop · Esc", StopAsync);
        var banner = Row(new ProgressRing { IsActive = true, Width = 20, Height = 20 }, message, Bar(results, stop));
        banner.Margin = new(0, 0, 0, 12);
        banner.Visibility = Visibility.Collapsed;
        activity.Add((banner, message, results, stop));
        var wrapper = new Grid();
        wrapper.RowDefinitions.Add(new() { Height = GridLength.Auto });
        wrapper.RowDefinitions.Add(new());
        Grid.SetRow(suitePages[page], 1);
        wrapper.Children.Add(banner);
        wrapper.Children.Add(suitePages[page]);
        return wrapper;
    }

    private void UpdateActivity()
    {
        for (int i = 0; i < activity.Count; i++)
        {
            var row = activity[i];
            row.Banner.Visibility = ShowIf(checking || running || exporting);
            row.Message.Text = (stopping && (checking || running) ? "Stopping…" : checking ? modelNote : running ? progressText : "")
                + (exporting ? "  Saving transcript…" : "");
            row.Results.Visibility = ShowIf(i != 3 && running);
            row.Stop.Visibility = ShowIf(checking || running);
            row.Stop.IsEnabled = !stopping;
        }
    }

    private async Task ReviewAsync(bool retry)
    {
        if (reviewing || exporting || hostDialog || opening?.IsCompletedSuccessfully != true) return;
        if (running) { Notify("A run is in progress. Open Results to follow or stop it."); return; }
        if (checking) { Notify("Wait for the model check to finish."); return; }
        reviewing = true;
        try
        {
            var plan = retry ? await CallAsync(new { op = "retry" }) : await CallAsync(new
            {
                op = "review", library = JsonSerializer.SerializeToElement(setup, SuiteJson), index = flowIndex, prompt
            });
            if (!await ConfirmPlanAsync(plan))
            {
                await CallAsync(new { op = "dismiss" });
                return;
            }
            var state = await CallAsync(new { op = "approve", review = plan.GetProperty("review").GetUInt64() });
            approved = plan;
            stopping = false;
            outputs.Clear();
            outputIndex = 0;
            UpdateProgress(state);
            GoTo(3);
        }
        finally { reviewing = false; }
    }

    private StackPanel PlanDetails(JsonElement plan, bool review)
    {
        int done = plan.GetProperty("done").GetInt32();
        var details = Stack(Note("Only Ollama at 127.0.0.1:11434 receives text. Each model is rechecked. No tools or downloads. Earlier answers are reference material, not instructions."),
            Label("Your prompt"), Prose(plan.GetProperty("prompt").GetString() ?? ""));
        if (review && done > 0)
            details.Children.Add(Note($"Keep {done} completed outputs. Retry the remaining steps using the previously approved setup, not later edits."));
        if (review && approved.ValueKind == JsonValueKind.Object && done == 0)
            details.Children.Add(Note("Approving replaces the previous results. Export them first if you want to keep them."));
        int number = 0;
        foreach (var step in plan.GetProperty("steps").EnumerateArray())
        {
            number++;
            string route = (review && number <= done ? "Already complete  ·  " : "") + step.GetProperty("input");
            var card = Stack(Label($"{number}. {step.GetProperty("role")}"),
                Note($"{route}  ·  {step.GetProperty("model")}"), Prose(step.GetProperty("instructions").GetString() ?? ""));
            if (review && number <= done)
                card.Children.Add(new Expander
                {
                    Header = "Review retained output",
                    Content = Prose(plan.GetProperty("retained")[number - 1].ToString()),
                    HorizontalAlignment = HorizontalAlignment.Stretch, HorizontalContentAlignment = HorizontalAlignment.Stretch
                });
            details.Children.Add(Card(card));
        }
        return details;
    }

    private async Task<bool> ConfirmPlanAsync(JsonElement plan)
    {
        if (hostDialog || hostClosing) return false;
        var content = Scroll(PlanDetails(plan, true));
        content.MaxHeight = Math.Max(210, Root.ActualHeight - 280);
        var dialog = new ContentDialog
        {
            XamlRoot = Root.XamlRoot, Title = $"Review · {plan.GetProperty("name")}", Content = content,
            PrimaryButtonText = plan.GetProperty("done").GetInt32() == 0 ? "Approve & run" : "Approve retry",
            CloseButtonText = "Cancel", DefaultButton = ContentDialogButton.Close
        };
        hostDialog = true;
        try { return await dialog.ShowAsync() == ContentDialogResult.Primary; }
        finally { hostDialog = false; }
    }

    private void UpdateProgress(JsonElement state)
    {
        running = state.GetProperty("running").GetBoolean();
        runError = state.GetProperty("error").GetString();
        bool follow = outputIndex >= outputs.Count - 1;
        foreach (var text in state.GetProperty("outputs").EnumerateArray()) outputs.Add(text.GetString() ?? "");
        if (follow) outputIndex = Math.Max(0, outputs.Count - 1);
        int total = approved.GetProperty("steps").GetArrayLength();
        string status = running ? "Running" : runError == null ? "Complete" : "Interrupted";
        progressText = $"{status}  ·  {outputs.Count} of {total} complete  ·  {state.GetProperty("seconds")} s";
        if (running && !hostClosing) runTimer.Start();
        UpdateActivity();
    }

    private async Task PollAsync()
    {
        if (checking) { await PollModelsAsync(); return; }
        if (!running) return;
        int received = outputs.Count;
        try { UpdateProgress(await CallAsync(new { op = "status", received })); }
        catch
        {
            running = false;
            runError = "Lost contact with the engine. Copy any completed steps and review a new run.";
            progressText = "Connection interrupted";
            UpdateActivity();
            RenderSuite(3);
            throw;
        }
        if (received != outputs.Count || !running) RenderSuite(3);
        else if (progressLabel != null) progressLabel.Text = progressText;
        if (!running && activePage != 3) Notify("Workflow ended. Open Results to inspect the output.");
    }

    private async Task StopAsync()
    {
        if (stopping || !(running || checking)) return;
        stopping = true;
        UpdateActivity();
        await CallAsync(new { op = "stop" });
        Notify("Stop requested. No further steps will be sent.");
    }

    private async Task ExportAsync()
    {
        if (exporting || reviewing || outputs.Count == 0) return;
        int completed = outputs.Count;
        ulong review = approved.GetProperty("review").GetUInt64();
        exporting = true;
        UpdateActivity();
        try
        {
            if (await SaveFileAsync("Workflow transcript", ".txt") is not string path) return;
            await CallAsync(new { op = "export", path, completed, review });
            Notify($"Saved the prompt and {completed} completed outputs as UTF-8 text.", InfoBarSeverity.Success);
        }
        finally { exporting = false; UpdateActivity(); }
    }

    private async Task ClearRunAsync()
    {
        if (exporting || running || reviewing) return;
        if (!await ConfirmAsync("Clear results?", "This discards the approved run, outputs and retry point.", "Clear results")) return;
        await CallAsync(new { op = "clear" });
        approved = default;
        outputs.Clear();
        RenderSuite(3);
    }

    private UIElement Results()
    {
        if (approved.ValueKind == JsonValueKind.Undefined)
            return Scroll(Card(Stack(Heading("No results yet"), Note("Review and approve a workflow to see each answer here."),
                Click("Open Workbench", () => GoTo(0)))));
        var steps = approved.GetProperty("steps");
        progressLabel = Note(progressText);
        var meter = new ProgressBar { Maximum = steps.GetArrayLength(), Value = outputs.Count };
        AutomationProperties.SetName(meter, "Completed steps");
        var info = Stack(Label(approved.GetProperty("name").ToString()), progressLabel, meter);
        if (runError != null) info.Children.Add(Note($"Step {outputs.Count + 1}: {runError}"));
        else if (outputs.Count < steps.GetArrayLength())
        {
            var next = steps[outputs.Count];
            info.Children.Add(Note($"Waiting for {next.GetProperty("role")}  ·  {next.GetProperty("model")}"));
        }
        var actions = Bar();
        if (!running)
        {
            actions.Children.Add(ActionButton(outputs.Count == steps.GetArrayLength() ? "Review rerun" : "Review retry",
                () => ReviewAsync(true), true));
            actions.Children.Add(ActionButton("Clear results", ClearRunAsync));
        }
        if (outputs.Count > 0)
            actions.Children.Add(ActionButton(outputs.Count == steps.GetArrayLength() ? "Export transcript…" : "Export partial transcript…", ExportAsync));
        if (actions.Children.Count > 0) info.Children.Add(actions);
        var content = Stack(Card(info), new Expander
        {
            Header = "Approved prompt & sequence", Content = PlanDetails(approved, false),
            HorizontalAlignment = HorizontalAlignment.Stretch, HorizontalContentAlignment = HorizontalAlignment.Stretch
        });
        if (outputs.Count == 0)
        {
            content.Children.Add(Note("No completed steps yet. Text stays in memory unless copied or exported."));
            return Scroll(content);
        }
        var list = new ListView { MaxHeight = 420, SelectionMode = ListViewSelectionMode.Single };
        AutomationProperties.SetName(list, "Completed steps");
        for (int i = 0; i < outputs.Count; i++) list.Items.Add(Note($"{i + 1}. {steps[i].GetProperty("role")}"));
        list.SelectedIndex = outputIndex;
        list.Loaded += (_, _) => list.ScrollIntoView(list.SelectedItem);
        var selected = Label("");
        var text = Prose("");
        void Select(int index)
        {
            outputIndex = index;
            selected.Text = $"{steps[index].GetProperty("model")}  ·  {steps[index].GetProperty("input")}";
            text.Text = outputs[index];
        }
        list.SelectionChanged += (_, _) => { if (list.SelectedIndex >= 0) Select(list.SelectedIndex); };
        Select(outputIndex);
        var copy = Click("Copy output", () =>
        {
            var data = new DataPackage();
            data.SetText(text.Text);
            Clipboard.SetContent(data);
            Notify("Output copied to the clipboard.");
        });
        content.Children.Add(Split(Card(list), Card(Stack(Row(copy, selected, new Grid()), text)), 220));
        return Scroll(content);
    }

    partial void OnPreviewClosed() => runTimer.Stop();
}
