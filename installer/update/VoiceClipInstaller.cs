using System;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Windows.Forms;
using Microsoft.Win32;

internal static class VoiceClipInstaller
{
    private const string ExeName = "voiceclip.exe";

    [STAThread]
    private static int Main(string[] args)
    {
        bool silent = HasArg(args, "/silent");
        bool noLaunch = HasArg(args, "/no-launch");
        string target = ArgValue(args, "/target");

        try
        {
            if (Process.GetProcessesByName("voiceclip").Length > 0)
                throw new InvalidOperationException("VoiceClip is running. Exit it from the tray icon, then run the installer again.");

            if (String.IsNullOrWhiteSpace(target))
                target = FindExistingInstall();

            if (String.IsNullOrWhiteSpace(target) && !silent)
            {
                using (FolderBrowserDialog picker = new FolderBrowserDialog())
                {
                    picker.Description = "Select the folder containing the existing VoiceClip installation.";
                    picker.ShowNewFolderButton = false;
                    if (picker.ShowDialog() != DialogResult.OK)
                        return 1;
                    target = picker.SelectedPath;
                }
            }

            if (String.IsNullOrWhiteSpace(target))
                throw new DirectoryNotFoundException("The existing VoiceClip installation was not found.");

            target = Path.GetFullPath(target);
            string installedExe = Path.Combine(target, ExeName);
            if (!File.Exists(installedExe))
                throw new FileNotFoundException("The selected folder does not contain " + ExeName + ".");

            string backup = Path.Combine(target, "voiceclip-backup-" + DateTime.Now.ToString("yyyyMMdd-HHmmss") + ".exe");
            File.Copy(installedExe, backup, true);

            string models = Path.Combine(target, "models");
            Directory.CreateDirectory(models);
            WriteResource("VoiceClip.Payload.voiceclip.exe", installedExe);
            WriteResource("VoiceClip.Payload.en-fa.tzf.gz", Path.Combine(models, "en-fa.tzf.gz"));
            WriteResource("VoiceClip.Payload.silero_vad.onnx.gz", Path.Combine(models, "silero_vad.onnx.gz"));

            if (!silent)
                MessageBox.Show("VoiceClip 0.2.1 was installed successfully.\n\nLocation: " + target + "\nA backup of the previous executable was kept.", "VoiceClip update complete", MessageBoxButtons.OK, MessageBoxIcon.Information);

            if (!noLaunch)
                Process.Start(new ProcessStartInfo(installedExe) { WorkingDirectory = target, UseShellExecute = true });
            return 0;
        }
        catch (Exception error)
        {
            if (!silent)
                MessageBox.Show(error.Message, "VoiceClip update", MessageBoxButtons.OK, MessageBoxIcon.Error);
            else
                Console.Error.WriteLine(error.Message);
            return 2;
        }
    }

    private static void WriteResource(string name, string destination)
    {
        Assembly assembly = Assembly.GetExecutingAssembly();
        using (Stream source = assembly.GetManifestResourceStream(name))
        {
            if (source == null)
                throw new InvalidDataException("Installer payload is incomplete: " + name);
            string temporary = destination + ".installing";
            using (FileStream output = new FileStream(temporary, FileMode.Create, FileAccess.Write, FileShare.None))
                source.CopyTo(output);
            if (File.Exists(destination))
                File.Delete(destination);
            File.Move(temporary, destination);
        }
    }

    private static string FindExistingInstall()
    {
        RegistryKey[] roots = new RegistryKey[] { Registry.CurrentUser, Registry.LocalMachine };
        string[] paths = new string[] {
            @"Software\Microsoft\Windows\CurrentVersion\Uninstall",
            @"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"
        };
        foreach (RegistryKey root in roots)
        {
            foreach (string path in paths)
            {
                using (RegistryKey uninstall = root.OpenSubKey(path))
                {
                    if (uninstall == null) continue;
                    foreach (string name in uninstall.GetSubKeyNames())
                    {
                        using (RegistryKey entry = uninstall.OpenSubKey(name))
                        {
                            if (entry == null) continue;
                            string display = Convert.ToString(entry.GetValue("DisplayName"));
                            string location = Convert.ToString(entry.GetValue("InstallLocation"));
                            if (display.StartsWith("VoiceClip", StringComparison.OrdinalIgnoreCase) && File.Exists(Path.Combine(location, ExeName)))
                                return location;
                        }
                    }
                }
            }
        }

        string local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        string[] candidates = new string[] {
            Path.Combine(local, "VoiceClip"),
            Path.Combine(local, "Programs", "VoiceClip")
        };
        foreach (string candidate in candidates)
            if (File.Exists(Path.Combine(candidate, ExeName))) return candidate;
        return null;
    }

    private static bool HasArg(string[] args, string name)
    {
        foreach (string arg in args)
            if (String.Equals(arg, name, StringComparison.OrdinalIgnoreCase)) return true;
        return false;
    }

    private static string ArgValue(string[] args, string name)
    {
        for (int i = 0; i + 1 < args.Length; i++)
            if (String.Equals(args[i], name, StringComparison.OrdinalIgnoreCase)) return args[i + 1];
        return null;
    }
}
