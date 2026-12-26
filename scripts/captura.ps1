# Captura la ventana de Lumbra con el video incluido (lo que "shot" no recoge) y mide su memoria.
param([Parameter(Mandatory)][string]$Out, [int]$WaitMs = 0, [int]$Id = 0)
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Win {
  [StructLayout(LayoutKind.Sequential)] public struct R { public int L, T, Rr, B; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
}
'@
[void][Win]::SetProcessDPIAware()
Start-Sleep -Milliseconds $WaitMs
$p = Get-Process lumbra -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 -and (-not $Id -or $_.Id -eq $Id) } | Select-Object -First 1
if (-not $p) { 'Lumbra no esta abierta'; exit 1 }
$r = New-Object Win+R; [void][Win]::GetWindowRect($p.MainWindowHandle, [ref]$r)
$b = New-Object Drawing.Bitmap ($r.Rr - $r.L), ($r.B - $r.T)
$g = [Drawing.Graphics]::FromImage($b); $dc = $g.GetHdc()
[void][Win]::PrintWindow($p.MainWindowHandle, $dc, 2)
$g.ReleaseHdc($dc); $b.Save($Out); $g.Dispose(); $b.Dispose()
"RAM $([int]($p.WorkingSet64/1MB)) MB, privada $([int]($p.PrivateMemorySize64/1MB)) MB, CPU $([Math]::Round($p.TotalProcessorTime.TotalSeconds,1)) s"
