using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using ByteForge.Modules;
using ByteForge.Modules.Testing;

namespace ByteForge.Godot.Tests;

/// <summary>PATH is process-wide: these tests take turns.</summary>
[CollectionDefinition("process environment", DisableParallelization = true)]
public sealed class ProcessEnvironment;

/// <summary>The module with godot / gdformat replaced: records each run and answers with <paramref name="run"/>.</summary>
sealed class FakeGodot(Func<string, IReadOnlyList<string>, ProcessResult> run) : GodotModule
{
    public List<(string Program, string[] Arguments, string? Input, string? WorkingDirectory)> Runs { get; } = [];

    protected override Task<ProcessResult> RunAsync(string program, IReadOnlyList<string> arguments, string? input, string? workingDirectory)
    {
        lock (Runs)
        {
            Runs.Add((program, [.. arguments], input, workingDirectory));
        }
        return Task.FromResult(run(program, arguments));
    }
}

[Collection("process environment")]
public sealed class GodotTests : IDisposable
{
    readonly string dir = Directory.CreateTempSubdirectory("bf-godot-").FullName;
    readonly string? path = Environment.GetEnvironmentVariable("PATH");

    public GodotTests()
    {
        // No real godot or gdformat from this machine.
        Environment.SetEnvironmentVariable("PATH", Directory.CreateDirectory(Path.Combine(dir, "empty")).FullName);
    }

    public void Dispose()
    {
        Environment.SetEnvironmentVariable("PATH", path);
        try
        {
            Directory.Delete(dir, recursive: true);
        }
        catch (IOException)
        {
        }
    }

    string ModuleDir => Path.Combine(dir, "modules", "godot");

    string Project => Path.Combine(dir, "my game");

    /// <summary>A file in a Godot project ("my game" with project.godot).</summary>
    string ProjectFile(string relative)
    {
        Directory.CreateDirectory(Project);
        File.WriteAllText(Path.Combine(Project, "project.godot"), "config_version=5\n");
        var file = Path.Combine(Project, relative);
        Directory.CreateDirectory(Path.GetDirectoryName(file)!);
        File.WriteAllText(file, "extends Node\n");
        return file;
    }

    static JsonObject Command(string id) => new() { ["type"] = "executeCommand", ["id"] = id };

    static JsonObject Editor(string? file) => new() { ["type"] = "event", ["name"] = "editorChanged", ["path"] = file };

    [Fact]
    public async Task Registers_its_commands_and_the_gdformat_formatter()
    {
        await using var module = ModuleHarness.Start(new GodotModule(), ModuleDir);
        foreach (var (id, title) in new[] { ("godot.runProject", "Run Project"), ("godot.runScene", "Run Current Scene"), ("godot.openEditor", "Open Editor"), ("godot.checkScript", "Check Script") })
        {
            var command = await module.Next("registerCommand", m => m["id"]!.GetValue<string>() == id);
            Assert.Equal(title, command["title"]!.GetValue<string>());
            Assert.Equal("Godot", command["category"]!.GetValue<string>());
        }
        var formatter = await module.Next("registerFormatter");
        Assert.Equal("godot.gdformat", formatter["id"]!.GetValue<string>());
        Assert.Equal(["gd"], formatter["extensions"]!.AsArray().Select(e => e!.GetValue<string>()));
    }

    [Fact]
    public void Finds_the_project_above_the_file_else_in_the_workspace()
    {
        var script = ProjectFile(Path.Combine("scripts", "player", "player.gd"));
        Assert.Equal(Project, GodotModule.ProjectDir(script, null));
        Assert.Equal(Project, GodotModule.ProjectDir(null, Project));
        Assert.Equal(Project, GodotModule.ProjectDir(Path.Combine(dir, "elsewhere.txt"), Project));
        Assert.Null(GodotModule.ProjectDir(Path.Combine(dir, "elsewhere.txt"), dir));
        Assert.Equal("res://scripts/player/player.gd", GodotModule.ResPath(Project, script));
    }

    [Fact]
    public async Task Runs_the_project_the_scene_and_the_editor_in_a_terminal()
    {
        var scene = ProjectFile(Path.Combine("scenes", "main level.tscn"));
        await using var module = ModuleHarness.Start(new GodotModule(), ModuleDir);
        module.Activate(dir, new() { ["godot.executable"] = " godot4 " });
        module.Send(Editor(scene));
        var godotPath = $"godot4 --path {GodotModule.Quote(Project)}";

        module.Send(Command("godot.runProject"));
        var run = await module.Next("runInTerminal");
        Assert.Equal("Godot Run: my game", run["title"]!.GetValue<string>());
        Assert.Equal(godotPath, run["command"]!.GetValue<string>());
        Assert.Equal(Project, run["cwd"]!.GetValue<string>());
        Assert.True(run["saveAll"]!.GetValue<bool>());

        module.Send(Command("godot.runScene"));
        var runScene = await module.Next("runInTerminal");
        Assert.Equal("Godot Run: main level.tscn", runScene["title"]!.GetValue<string>());
        Assert.Equal($"{godotPath} {GodotModule.Quote("res://scenes/main level.tscn")}", runScene["command"]!.GetValue<string>());

        module.Send(Command("godot.openEditor"));
        var editor = await module.Next("runInTerminal");
        Assert.Equal($"godot4 --editor --path {GodotModule.Quote(Project)}", editor["command"]!.GetValue<string>());
    }

    [Fact]
    public async Task Builds_a_CSharp_project_before_running_it_but_not_for_the_editor()
    {
        var scene = ProjectFile("Main.tscn");
        var csproj = Path.Combine(Project, "My Game.csproj");
        File.WriteAllText(csproj, "<Project Sdk=\"Godot.NET.Sdk/4.8.0\" />");
        await using var module = ModuleHarness.Start(new GodotModule(), ModuleDir);
        module.Activate(dir, new() { ["godot.executable"] = "godot" });
        module.Send(Editor(scene));
        var build = $"dotnet build {GodotModule.Quote(csproj)} && godot --path {GodotModule.Quote(Project)}";

        module.Send(Command("godot.runProject"));
        Assert.Equal(build, (await module.Next("runInTerminal"))["command"]!.GetValue<string>());
        module.Send(Command("godot.runScene"));
        Assert.Equal($"{build} res://Main.tscn", (await module.Next("runInTerminal"))["command"]!.GetValue<string>());
        module.Send(Command("godot.openEditor"));
        Assert.Equal($"godot --editor --path {GodotModule.Quote(Project)}", (await module.Next("runInTerminal"))["command"]!.GetValue<string>());
    }

    [Fact]
    public async Task Commands_need_a_project_the_right_file_and_godot()
    {
        await using var module = ModuleHarness.Start(new GodotModule(), ModuleDir);
        module.Activate(dir);
        module.Send(Editor(Path.Combine(dir, "notes.txt")));
        module.Send(Command("godot.runProject"));
        await module.Next("log", m => m["text"]!.GetValue<string>() == GodotModule.NoProject);
        await module.Next("showView", m => m["id"]!.GetValue<string>() == "output");

        module.Send(Command("godot.runScene"));
        await module.Next("log", m => m["text"]!.GetValue<string>() == "godot: open a scene (.tscn) first.");

        module.Send(Editor(ProjectFile("player.GD")));
        module.Send(Command("godot.checkScript"));
        await module.Next("log", m => m["text"]!.GetValue<string>() == GodotModule.NoGodot);
    }

    [Fact]
    public async Task Check_Script_runs_godot_headless_and_goes_to_the_error()
    {
        var script = ProjectFile(Path.Combine("scripts", "player.gd"));
        var other = Path.Combine(Project, "scripts", "base.gd");
        var output = "Godot Engine v4.3.stable.official\n\nSCRIPT ERROR: Parse Error: Expected end of statement after expression, found \"Identifier\" instead.\n          at: GDScript::reload (res://scripts/base.gd:7)\nERROR: Failed to load script \"res://scripts/base.gd\" with error \"Parse error\".\n";
        var fake = new FakeGodot((_, _) => new(1, "", output));
        await using var module = ModuleHarness.Start(fake, ModuleDir);
        module.Activate(dir, new() { ["godot.executable"] = "godot-mono" });
        module.Send(Editor(script));
        module.Send(Command("godot.checkScript"));
        await module.Next("log", m => m["text"]!.GetValue<string>() == "godot: base.gd:7: Parse Error: Expected end of statement after expression, found \"Identifier\" instead.");
        var open = await module.Next("openFile");
        Assert.Equal(other, open["path"]!.GetValue<string>());
        Assert.Equal(6, open["line"]!.GetValue<int>());
        var run = Assert.Single(fake.Runs);
        Assert.Equal("godot-mono", run.Program);
        Assert.Equal(["--headless", "--path", Project, "--check-only", "--script", "res://scripts/player.gd"], run.Arguments);
        Assert.Equal(Project, run.WorkingDirectory);
    }

    [Fact]
    public async Task Check_Script_reports_a_clean_script_and_a_failure_without_an_error_line()
    {
        var script = ProjectFile("a.gd");
        await using (var module = ModuleHarness.Start(new FakeGodot((_, _) => new(0, "Godot Engine v4.3.stable.official\n", "")), ModuleDir))
        {
            module.Activate(dir, new() { ["godot.executable"] = "godot" });
            module.Send(Editor(script));
            module.Send(Command("godot.checkScript"));
            await module.Next("log", m => m["text"]!.GetValue<string>() == "godot: a.gd: no errors.");
        }
        await using (var module = ModuleHarness.Start(new FakeGodot((_, _) => new(139, "", "")), ModuleDir))
        {
            module.Activate(dir, new() { ["godot.executable"] = "godot" });
            module.Send(Editor(script));
            module.Send(Command("godot.checkScript"));
            await module.Next("log", m => m["text"]!.GetValue<string>() == "godot: check failed (exit code 139)");
        }
    }

    [Theory]
    [InlineData("SCRIPT ERROR: Parse Error: Unexpected \"Indent\".\r\n   at: GDScript::reload (res://a.gd:3)\r\n", "a.gd:3: Parse Error: Unexpected \"Indent\".", 3, "res://a.gd")]
    [InlineData("ERROR: res://ui/hud.gd:12 - Parse Error: Identifier \"foo\" not declared in the current scope.", "hud.gd:12: Parse Error: Identifier \"foo\" not declared in the current scope.", 12, "res://ui/hud.gd")]
    [InlineData("ERROR: Can't open project at 'x'.", "Can't open project at 'x'.", null, null)]
    public void Parses_error_output(string output, string message, int? line, string? res)
    {
        var error = GodotModule.ParseError(output);
        Assert.NotNull(error);
        Assert.Equal(message, error.Message);
        Assert.Equal(line, error.Line);
        Assert.Equal(res, error.ResPath);
    }

    [Fact]
    public void Output_without_errors_parses_to_null() =>
        Assert.Null(GodotModule.ParseError("Godot Engine v4.3.stable.official - https://godotengine.org\nWARNING: something\n"));

    [Fact]
    public async Task Formats_through_gdformat_from_the_files_folder()
    {
        var script = ProjectFile("a.gd");
        var gdformat = Path.Combine(dir, "gdformat-bin");
        File.WriteAllText(gdformat, "");
        var fake = new FakeGodot((_, _) => new(0, "var x = 1\r\n", ""));
        await using var module = ModuleHarness.Start(fake, ModuleDir);
        module.Activate(dir, new() { ["godot.gdformatPath"] = gdformat });
        module.Send(new() { ["type"] = "format", ["requestId"] = 3, ["path"] = script, ["text"] = "var  x=1" });
        Assert.Equal("var x = 1\n", (await module.Next("formatResult"))["text"]!.GetValue<string>());
        var run = Assert.Single(fake.Runs);
        Assert.Equal(gdformat, run.Program);
        Assert.Equal(["-"], run.Arguments);
        Assert.Equal("var  x=1", run.Input);
        Assert.Equal(Project, run.WorkingDirectory);
    }

    [Fact]
    public async Task Reports_gdformat_errors_and_a_missing_gdformat()
    {
        await using (var module = ModuleHarness.Start(new FakeGodot((_, _) => new(0, "", "")), ModuleDir))
        {
            module.Activate(dir);
            module.Send(new() { ["type"] = "format", ["requestId"] = 1, ["text"] = "x" });
            Assert.Equal(GodotModule.GdformatMissing, (await module.Next("formatResult"))["error"]!.GetValue<string>());
        }
        var gdformat = Path.Combine(dir, "gdformat-bin");
        File.WriteAllText(gdformat, "");
        await using (var module = ModuleHarness.Start(new FakeGodot((_, _) => new(1, "", "\nlark.exceptions.UnexpectedToken: bad\nmore\n")), ModuleDir))
        {
            module.Activate(dir, new() { ["godot.gdformatPath"] = gdformat });
            module.Send(new() { ["type"] = "format", ["requestId"] = 1, ["text"] = "x" });
            Assert.Equal("gdformat: lark.exceptions.UnexpectedToken: bad", (await module.Next("formatResult"))["error"]!.GetValue<string>());
        }
    }

    /// <summary>Every highlight and detect pattern in module.json compiles (.NET's syntax is close to Rust's regex here).</summary>
    static JsonObject Bake(string scene) => new() { ["type"] = "event", ["name"] = "godotBake", ["path"] = scene };

    /// <summary>Waits (up to 10 s) until one of the files is there; returns it.</summary>
    static async Task<string> FirstOf(params string[] files)
    {
        for (var i = 0; i < 200; i++)
        {
            if (files.FirstOrDefault(File.Exists) is { } found)
            {
                return found;
            }
            await Task.Delay(50);
        }
        throw new TimeoutException(string.Join(", ", files));
    }

    [Fact]
    public async Task Bakes_a_scene_with_godot_headless_for_the_designer()
    {
        var scene = ProjectFile(".godot/byteforge/level-1234.tscn");
        var output = Path.ChangeExtension(scene, ".bake");
        // Godot writes the bake (its last argument).
        var fake = new FakeGodot((program, args) =>
        {
            if (program == "godot")
            {
                File.WriteAllText(args[^1], "BFGB");
            }
            return new(0, "", "");
        });
        await using var module = ModuleHarness.Start(fake, ModuleDir);
        module.Activate(dir, new() { ["godot.executable"] = "godot" });
        module.Send(Bake(scene));
        Assert.Equal(output, await FirstOf(output, Path.ChangeExtension(scene, ".err")));
        var run = Assert.Single(fake.Runs);
        Assert.Equal(["--headless", "--path", Project, "--script", "res://.godot/byteforge/bake.gd", "--", "res://.godot/byteforge/level-1234.tscn", output], run.Arguments);
        Assert.Equal(GodotModule.BakeScript, File.ReadAllText(Path.Combine(Project, ".godot", "byteforge", "bake.gd")));
    }

    [Fact]
    public async Task Builds_CSharp_for_a_bake_only_when_a_script_changed()
    {
        var scene = ProjectFile(".godot/byteforge/level.tscn");
        var csproj = Path.Combine(Project, "Game.csproj");
        File.WriteAllText(csproj, "<Project Sdk=\"Godot.NET.Sdk/4.8.0\" />");
        var script = Path.Combine(Project, "scripts", "Tree.cs");
        Directory.CreateDirectory(Path.GetDirectoryName(script)!);
        File.WriteAllText(script, "class Tree {}");
        Assert.True(GodotModule.CSharpStale(Project, csproj), "never built");
        var dll = Path.Combine(Project, ".godot", "mono", "temp", "bin", "Debug", "Game.dll");
        Directory.CreateDirectory(Path.GetDirectoryName(dll)!);
        File.WriteAllText(dll, "");
        File.SetLastWriteTimeUtc(script, DateTime.UtcNow.AddMinutes(-5));
        File.SetLastWriteTimeUtc(csproj, DateTime.UtcNow.AddMinutes(-5));
        Assert.False(GodotModule.CSharpStale(Project, csproj), "built after the last change");
        File.SetLastWriteTimeUtc(script, DateTime.UtcNow.AddMinutes(5));
        Assert.True(GodotModule.CSharpStale(Project, csproj), "a script changed");

        // Stale: dotnet build, then Godot; a failed build stops there and says why.
        var fake = new FakeGodot((program, args) => program == "dotnet" ? new(1, "Tree.cs(1,1): error CS1002: ; expected\n", "") : new(0, "", ""));
        await using var module = ModuleHarness.Start(fake, ModuleDir);
        module.Activate(dir, new() { ["godot.executable"] = "godot" });
        module.Send(Bake(scene));
        var err = await FirstOf(Path.ChangeExtension(scene, ".err"));
        Assert.Contains("dotnet build failed", File.ReadAllText(err));
        Assert.Contains("CS1002", File.ReadAllText(err));
        Assert.Equal(["dotnet"], fake.Runs.Select(r => r.Program));
        Assert.Equal(["build", csproj], fake.Runs[0].Arguments);
    }

    [Fact]
    public async Task A_bake_that_fails_says_why()
    {
        var scene = ProjectFile(".godot/byteforge/level.tscn");
        var err = Path.ChangeExtension(scene, ".err");
        await using (var module = ModuleHarness.Start(new FakeGodot((_, _) => new(1, "", "ERROR: Failed loading resource: res://missing.tscn\n")), ModuleDir))
        {
            module.Activate(dir, new() { ["godot.executable"] = "godot" });
            module.Send(Bake(scene));
            var text = File.ReadAllText(await FirstOf(err));
            Assert.Contains("exit code 1", text);
            Assert.Contains("res://missing.tscn", text);
        }
        File.Delete(err);
        await using (var module = ModuleHarness.Start(new GodotModule(), ModuleDir))
        {
            module.Activate(dir);
            module.Send(Bake(scene));
            Assert.Equal(GodotModule.NoGodot, File.ReadAllText(await FirstOf(err)));
        }
    }

    [Fact]
    public void Module_json_patterns_compile()
    {
        var manifest = Path.Combine(AppContext.BaseDirectory, "..", "..", "module.json");
        var json = JsonNode.Parse(File.ReadAllText(manifest), documentOptions: new() { CommentHandling = System.Text.Json.JsonCommentHandling.Skip })!;
        var languages = json["languages"]!.AsArray();
        Assert.Equal(3, languages.Count);
        foreach (var language in languages)
        {
            foreach (var rule in language!["rules"]!.AsArray())
            {
                _ = new Regex(rule!["match"]!.GetValue<string>());
            }
            foreach (var detect in language!["detect"]!.AsArray())
            {
                _ = new Regex(detect!.GetValue<string>(), RegexOptions.Multiline);
            }
        }
    }
}
