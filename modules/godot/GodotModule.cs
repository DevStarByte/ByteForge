using System.Text;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using ByteForge.Modules;

namespace ByteForge.Godot;

public static class Entry
{
    public static Task ByteForgeMain(TextReader input, TextWriter output, string moduleDir, CancellationToken cancel) =>
        ModuleRunner.RunAsync<GodotModule>(input, output, moduleDir, cancel);
}

/// <summary>
/// Godot: run the project or the open scene in a terminal, open the Godot editor, check a GDScript file, and
/// format it with gdformat. Highlighting and the file icons are declared in module.json. The project is the
/// folder with project.godot above the open file, else the workspace when it has one. Godot is
/// "godot.executable" from the settings, else the first of godot, godot4, godot-mono on PATH. C# projects are
/// built with dotnet build before they run: Godot's command line, unlike its editor, runs the last build.
/// </summary>
public partial class GodotModule : Module
{
    public static readonly string[] Executables = ["godot", "godot4", "godot-mono"];

    public const string NoGodot = "godot: Godot isn't found (install Godot 4, or set \"godot.executable\").";
    public const string NoProject = "godot: no project.godot above the open file or in the workspace.";
    public const string GdformatMissing = "gdformat isn't installed (pip install gdtoolkit), or set \"godot.gdformatPath\".";

    /// <summary>The file in the active editor (editorChanged).</summary>
    public string? EditorPath { get; private set; }

    protected override Task OnStartAsync()
    {
        RegisterCommand("godot.runProject", "Run Project", "Godot");
        RegisterCommand("godot.runScene", "Run Current Scene", "Godot");
        RegisterCommand("godot.openEditor", "Open Editor", "Godot");
        RegisterCommand("godot.checkScript", "Check Script", "Godot");
        RegisterFormatter("godot.gdformat", "gdformat", "gd");
        return Task.CompletedTask;
    }

    protected override Task OnEventAsync(string name, JsonObject message)
    {
        if (name == "editorChanged")
        {
            EditorPath = message["path"]?.GetValue<string>();
        }
        else if (name == "godotBake" && message["path"]?.GetValue<string>() is { } scene)
        {
            // In the background: the next messages (commands, formatting) don't wait for Godot.
            LastBake = Task.Run(() => BakeAsync(scene));
        }
        return Task.CompletedTask;
    }

    // ── the scene designer's 3D view ──

    /// <summary>The last bake started (tests wait on it).</summary>
    public Task LastBake { get; private set; } = Task.CompletedTask;

    /// <summary>Scenes being baked, and whether another bake was asked for meanwhile.</summary>
    readonly Dictionary<string, bool> baking = new(StringComparer.Ordinal);

    /// <summary>
    /// ByteForge's scene designer asks for the meshes of a scene (a copy of its text in the project's
    /// .godot/byteforge folder): Godot loads it headless, lets its scripts build it and writes the meshes to
    /// <c>scene.bake</c>, or the reason it couldn't to <c>scene.err</c>. A C# project is built first when a script
    /// changed since the last build. Asked again while it runs, it runs once more afterwards.
    /// </summary>
    public async Task BakeAsync(string scene)
    {
        lock (baking)
        {
            if (baking.ContainsKey(scene))
            {
                baking[scene] = true;
                return;
            }
            baking[scene] = false;
        }
        while (true)
        {
            try
            {
                await BakeOnceAsync(scene);
            }
            catch (Exception e)
            {
                WriteBakeError(scene, e.Message);
            }
            lock (baking)
            {
                if (!baking[scene])
                {
                    baking.Remove(scene);
                    return;
                }
                baking[scene] = false;
            }
        }
    }

    static void WriteBakeError(string scene, string message)
    {
        try
        {
            File.WriteAllText(Path.ChangeExtension(scene, ".err"), message.Trim());
        }
        catch (IOException)
        {
        }
    }

    static string Tail(string text, int lines = 15) => string.Join('\n', text.Trim().Split('\n').TakeLast(lines));

    async Task BakeOnceAsync(string scene)
    {
        var err = Path.ChangeExtension(scene, ".err");
        var output = Path.ChangeExtension(scene, ".bake");
        File.Delete(err);
        if (ProjectDir(scene, Workspace) is not { } project)
        {
            WriteBakeError(scene, NoProject);
            return;
        }
        if (Godot() is not { } godot)
        {
            WriteBakeError(scene, NoGodot);
            return;
        }
        if (CSharpProject(project) is { } csproj && CSharpStale(project, csproj))
        {
            var build = await RunAsync("dotnet", ["build", csproj], null, project);
            if (build.ExitCode != 0)
            {
                WriteBakeError(scene, "dotnet build failed:\n" + Tail(build.Output + build.Error));
                return;
            }
        }
        var script = Path.Combine(project, ".godot", "byteforge", "bake.gd");
        Directory.CreateDirectory(Path.GetDirectoryName(script)!);
        if (!File.Exists(script) || File.ReadAllText(script) != BakeScript)
        {
            File.WriteAllText(script, BakeScript);
        }
        var started = DateTime.UtcNow;
        var run = await RunAsync(godot, ["--headless", "--path", project, "--script", ResPath(project, script), "--", ResPath(project, scene), output], null, project);
        if (!File.Exists(output) || File.GetLastWriteTimeUtc(output) < started.AddSeconds(-2))
        {
            WriteBakeError(scene, $"Godot couldn't build the scene (exit code {run.ExitCode}):\n" + Tail(run.Output + run.Error));
        }
    }

    /// <summary>Whether a C# script (or the project file) is newer than the assembly Godot last built.</summary>
    public static bool CSharpStale(string project, string csproj)
    {
        var dll = Path.Combine(project, ".godot", "mono", "temp", "bin", "Debug", Path.GetFileNameWithoutExtension(csproj) + ".dll");
        if (!File.Exists(dll))
        {
            return true;
        }
        var built = File.GetLastWriteTimeUtc(dll);
        if (File.GetLastWriteTimeUtc(csproj) > built)
        {
            return true;
        }
        var skip = new[] { ".godot", ".git", "bin", "obj", "addons" };
        var dirs = new Stack<string>([project]);
        while (dirs.TryPop(out var dir))
        {
            foreach (var sub in Directory.EnumerateDirectories(dir))
            {
                if (!skip.Contains(Path.GetFileName(sub), StringComparer.OrdinalIgnoreCase))
                {
                    dirs.Push(sub);
                }
            }
            if (Directory.EnumerateFiles(dir, "*.cs").Any(f => File.GetLastWriteTimeUtc(f) > built))
            {
                return true;
            }
        }
        return false;
    }

    /// <summary>
    /// The GDScript Godot runs for a bake: it loads the scene, waits two frames for its scripts, and writes every
    /// visible mesh (MeshInstance3D, CSG, MultiMesh) relative to the node of the scene file it belongs to, with
    /// its material's color. The format is ByteForge's (bf_core::godot::read_bake).
    /// </summary>
    public const string BakeScript = """
# ByteForge's Godot scene designer: loads a scene, lets its scripts build it, and writes its meshes, each
# relative to the node of the scene file it belongs to (so the designer can move them with that node).
extends SceneTree

func _initialize():
	var args = OS.get_cmdline_user_args()
	var packed = load(args[0])
	if packed == null:
		printerr("ByteForge bake: can't load ", args[0])
		quit(2)
		return
	var root = packed.instantiate()
	get_root().add_child(root)
	await process_frame
	await process_frame
	var parts = []
	for n in _all(root):
		if not (n is VisualInstance3D) or not n.is_visible_in_tree():
			continue
		if n is MeshInstance3D and n.mesh:
			for s in n.mesh.get_surface_count():
				parts.append([n, Transform3D.IDENTITY, n.mesh, s, _material(n, n.mesh, s)])
		elif n is CSGShape3D and n.is_root_shape():
			var m = n.get_meshes()
			if m.size() == 2 and m[1]:
				for s in m[1].get_surface_count():
					parts.append([n, m[0], m[1], s, n.material_override if n.material_override else m[1].surface_get_material(s)])
		elif n is MultiMeshInstance3D and n.multimesh and n.multimesh.mesh:
			var mm = n.multimesh
			var count = mm.instance_count if mm.visible_instance_count < 0 else mm.visible_instance_count
			for i in min(count, 2000):
				for s in mm.mesh.get_surface_count():
					parts.append([n, mm.get_instance_transform(i), mm.mesh, s, n.material_override if n.material_override else mm.mesh.surface_get_material(s)])
	var written = 0
	var buf = StreamPeerBuffer.new()
	for p in parts:
		var node = p[0]
		var mesh = p[2]
		if mesh is ArrayMesh and mesh.surface_get_primitive_type(p[3]) != Mesh.PRIMITIVE_TRIANGLES:
			continue
		var a = mesh.surface_get_arrays(p[3])
		if a.is_empty() or a[Mesh.ARRAY_VERTEX] == null or a[Mesh.ARRAY_VERTEX].is_empty():
			continue
		var owner = node
		while owner != root and owner.owner != root:
			owner = owner.get_parent()
		var to_owner = node.global_transform * p[1]
		if owner is Node3D:
			to_owner = owner.global_transform.affine_inverse() * to_owner
		var verts: PackedVector3Array = to_owner * a[Mesh.ARRAY_VERTEX]
		var idx = a[Mesh.ARRAY_INDEX]
		var path = str(root.get_path_to(owner)).to_utf8_buffer()
		buf.put_32(path.size())
		buf.put_data(path)
		buf.put_32(_color(p[4]).to_rgba32())
		buf.put_32(verts.size())
		buf.put_data(verts.to_byte_array())
		if idx == null:
			buf.put_32(0)
		else:
			buf.put_32(idx.size())
			buf.put_data(idx.to_byte_array())
		written += 1
	var f = FileAccess.open(args[1] + ".tmp", FileAccess.WRITE)
	f.store_buffer("BFGB".to_ascii_buffer())
	f.store_32(1)
	f.store_32(written)
	f.store_buffer(buf.data_array)
	f.close()
	DirAccess.remove_absolute(args[1])
	DirAccess.rename_absolute(args[1] + ".tmp", args[1])
	root.free()
	quit()

func _material(n, mesh, s):
	if n.material_override:
		return n.material_override
	var m = n.get_surface_override_material(s)
	return m if m else mesh.surface_get_material(s)

func _color(m):
	if m is BaseMaterial3D:
		return m.albedo_color
	if m is ShaderMaterial:
		for key in ["albedo", "albedo_color", "color", "base_color"]:
			var v = m.get_shader_parameter(key)
			if v is Color:
				return v
	return Color(0.8, 0.8, 0.8)

func _all(n):
	var out = [n]
	for c in n.get_children(true):
		out.append_array(_all(c))
	return out

""";

    /// <summary>Runs a program to its end; tests override it.</summary>
    protected virtual Task<ProcessResult> RunAsync(string program, IReadOnlyList<string> arguments, string? input, string? workingDirectory) =>
        Programs.RunAsync(program, arguments, input: input, workingDirectory: workingDirectory, timeout: TimeSpan.FromSeconds(60), cancel: Stopping);

    /// <summary>The configured program (a name on PATH or a path), else the first of <paramref name="names"/> on PATH.</summary>
    public static string? FindTool(string? configured, IEnumerable<string> names)
    {
        if (!string.IsNullOrWhiteSpace(configured))
        {
            return Programs.Which(configured.Trim()) ?? configured.Trim();
        }
        foreach (var name in names)
        {
            if (Programs.Which(name) is { } found)
            {
                return found;
            }
        }
        return null;
    }

    public string? Godot() => FindTool(SettingString("godot.executable"), Executables);

    /// <summary>The nearest folder with project.godot from <paramref name="file"/>'s folder up, else the workspace when it has one.</summary>
    public static string? ProjectDir(string? file, string? workspace)
    {
        for (var dir = string.IsNullOrEmpty(file) ? null : Path.GetDirectoryName(Path.GetFullPath(file)); dir != null; dir = Path.GetDirectoryName(dir))
        {
            if (File.Exists(Path.Combine(dir, "project.godot")))
            {
                return dir;
            }
        }
        return !string.IsNullOrEmpty(workspace) && File.Exists(Path.Combine(workspace, "project.godot")) ? workspace : null;
    }

    /// <summary>The C# project Godot made in the project folder (named after the game), or null for a GDScript-only project.</summary>
    public static string? CSharpProject(string project) =>
        Directory.EnumerateFiles(project, "*.csproj").Order(StringComparer.Ordinal).FirstOrDefault();

    /// <summary>The res:// path of a file inside the project.</summary>
    public static string ResPath(string project, string file) => "res://" + Path.GetRelativePath(project, file).Replace('\\', '/');

    // ── commands ──

    protected override async Task OnCommandAsync(string id)
    {
        switch (id)
        {
            case "godot.runProject":
                Launch("Run", [], null, build: true);
                break;
            case "godot.runScene":
                if (CurrentFile([".tscn", ".scn"], "a scene (.tscn)") is { } scene)
                {
                    Launch("Run", [], scene, build: true);
                }
                break;
            case "godot.openEditor":
                Launch("Editor", ["--editor"], null, build: false);
                break;
            case "godot.checkScript":
                await CheckScript();
                break;
        }
    }

    string? CurrentFile(string[] extensions, string what)
    {
        var path = EditorPath;
        if (string.IsNullOrEmpty(path) || !extensions.Any(e => path.EndsWith(e, StringComparison.OrdinalIgnoreCase)))
        {
            Fail($"godot: open {what} first.");
            return null;
        }
        return path;
    }

    void Fail(string message)
    {
        Log(message);
        ShowView("output");
    }

    /// <summary>Godot and the project for the open file, or null after saying what's missing.</summary>
    (string Godot, string Project)? Target()
    {
        if (ProjectDir(EditorPath, Workspace) is not { } project)
        {
            Fail(NoProject);
            return null;
        }
        if (Godot() is not { } godot)
        {
            Fail(NoGodot);
            return null;
        }
        return (godot, project);
    }

    void Launch(string title, string[] flags, string? scene, bool build)
    {
        if (Target() is not var (godot, project))
        {
            return;
        }
        List<string> parts = [Quote(godot), .. flags, "--path", Quote(project)];
        if (scene != null)
        {
            parts.Add(Quote(ResPath(project, scene)));
        }
        var command = string.Join(' ', parts);
        if (build && CSharpProject(project) is { } csproj)
        {
            command = $"dotnet build {Quote(csproj)} && {command}";
        }
        var name = scene != null ? Path.GetFileName(scene) : Path.GetFileName(project);
        RunInTerminal($"Godot {title}: {name}", command, project, saveAll: true);
    }

    async Task CheckScript()
    {
        if (CurrentFile([".gd"], "a GDScript file (.gd)") is not { } path || Target() is not var (godot, project))
        {
            return;
        }
        ProcessResult result;
        try
        {
            result = await RunAsync(godot, ["--headless", "--path", project, "--check-only", "--script", ResPath(project, path)], null, project);
        }
        catch (Exception e) when (e is ModuleException or TimeoutException)
        {
            Fail($"godot: {e.Message}");
            return;
        }
        if (ParseError(result.Error + "\n" + result.Output) is not { } error)
        {
            if (result.Success)
            {
                Log($"godot: {Path.GetFileName(path)}: no errors.");
                return;
            }
            var first = (result.Error.Length > 0 ? result.Error : result.Output).Trim().Split('\n')[0].TrimEnd('\r');
            error = new(first.Length > 0 ? first : $"check failed (exit code {result.ExitCode})", null, null);
        }
        Fail($"godot: {error.Message}");
        // Godot reports 1-based lines; openFile takes 0-based ones. Errors in another script open that one.
        if (error.Line is { } line and > 0)
        {
            var file = error.ResPath is { } res ? Path.GetFullPath(Path.Combine(project, res["res://".Length..])) : path;
            OpenFile(file, line - 1, 0);
        }
    }

    /// <summary>
    /// The first error in Godot's output, or null when there is none. Godot 4 prints either
    /// "SCRIPT ERROR: Parse Error: …" followed by "   at: GDScript::reload (res://a.gd:3)", or
    /// "ERROR: res://a.gd:3 - Parse Error: …".
    /// </summary>
    public static ScriptError? ParseError(string output)
    {
        var lines = output.Replace("\r", "").Split('\n');
        for (var i = 0; i < lines.Length; i++)
        {
            var match = ErrorLine().Match(lines[i].Trim());
            if (!match.Success)
            {
                continue;
            }
            var message = match.Groups[3].Value.Trim();
            if (match.Groups[2].Success)
            {
                return new($"{Path.GetFileName(match.Groups[1].Value)}:{match.Groups[2].Value}: {message}", int.Parse(match.Groups[2].Value), match.Groups[1].Value);
            }
            if (i + 1 < lines.Length && AtLine().Match(lines[i + 1]) is { Success: true } at)
            {
                return new($"{Path.GetFileName(at.Groups[1].Value)}:{at.Groups[2].Value}: {message}", int.Parse(at.Groups[2].Value), at.Groups[1].Value);
            }
            return new(message, null, null);
        }
        return null;
    }

    [GeneratedRegex(@"^(?:SCRIPT )?ERROR:\s*(?:(res://[^\s:]+):(\d{1,9})\s*-\s*)?(.*)$")]
    private static partial Regex ErrorLine();

    [GeneratedRegex(@"^\s*at:.*\((res://[^\s:]+):(\d{1,9})\)")]
    private static partial Regex AtLine();

    // ── formatting ──

    protected override async Task<string> FormatAsync(string? path, string text)
    {
        var gdformat = FindTool(SettingString("godot.gdformatPath"), ["gdformat"]);
        if (gdformat == null || Programs.Which(gdformat) == null)
        {
            throw new ModuleException(GdformatMissing);
        }
        // gdformat is Python: on Windows its text mode writes "\r\n"; it reads either.
        ProcessResult result;
        try
        {
            // From the file's folder, so a .gdformatrc there or above applies.
            var folder = string.IsNullOrEmpty(path) ? null : Path.GetDirectoryName(path);
            result = await RunAsync(gdformat, ["-"], text, string.IsNullOrEmpty(folder) ? null : folder);
        }
        catch (Exception e) when (e is ModuleException or TimeoutException)
        {
            throw new ModuleException($"gdformat: {e.Message}");
        }
        if (!result.Success)
        {
            var first = (result.Error.Length > 0 ? result.Error : result.Output).Trim().Split('\n')[0].TrimEnd('\r');
            throw new ModuleException($"gdformat: {(first.Length > 0 ? first : "failed")}");
        }
        return result.Output.Replace("\r\n", "\n").Replace('\r', '\n');
    }

    // ── quoting for the terminal ──

    /// <summary>An argument for a command line: Windows' rules on Windows, a POSIX shell's elsewhere.</summary>
    public static string Quote(string argument) => OperatingSystem.IsWindows() ? WindowsQuote(argument) : PosixQuote(argument);

    /// <summary>One argument by the MS C runtime's rules (as Python's subprocess.list2cmdline).</summary>
    public static string WindowsQuote(string argument)
    {
        var result = new StringBuilder();
        var backslashes = 0;
        var needQuote = argument.Length == 0 || argument.Contains(' ') || argument.Contains('\t');
        if (needQuote)
        {
            result.Append('"');
        }
        foreach (var c in argument)
        {
            if (c == '\\')
            {
                backslashes++;
            }
            else if (c == '"')
            {
                result.Append('\\', backslashes * 2).Append("\\\"");
                backslashes = 0;
            }
            else
            {
                result.Append('\\', backslashes).Append(c);
                backslashes = 0;
            }
        }
        result.Append('\\', backslashes);
        if (needQuote)
        {
            result.Append('\\', backslashes).Append('"');
        }
        return result.ToString();
    }

    /// <summary>As Python's shlex.quote.</summary>
    public static string PosixQuote(string argument)
    {
        if (argument.Length == 0)
        {
            return "''";
        }
        if (Safe().IsMatch(argument))
        {
            return argument;
        }
        return "'" + argument.Replace("'", "'\"'\"'") + "'";
    }

    [GeneratedRegex(@"^[A-Za-z0-9_@%+=:,./-]+$")]
    private static partial Regex Safe();
}

/// <summary>A script error: the message to log, its line (1-based) and the script's res:// path, when known.</summary>
public sealed record ScriptError(string Message, int? Line, string? ResPath);
