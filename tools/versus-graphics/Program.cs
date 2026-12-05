using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Globalization;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Forms;

namespace VersusGraphics
{
    internal static class Native
    {
        [DllImport("user32.dll", SetLastError = true)]
        public static extern IntPtr FindWindow(string lpClassName, string lpWindowName);

        [DllImport("user32.dll")]
        public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);

        [DllImport("user32.dll")]
        public static extern bool SetForegroundWindow(IntPtr hWnd);

        public const int SW_RESTORE = 9;
    }

    internal sealed class SettingRow
    {
        public string Label;
        public string Description;
        public bool IsLive;
        public bool IsAction;
        public Color ActionColor;
        public Func<string> GetValue;
        public Action<int> Step; // -1 or +1, or 0 for Enter/Click action
    }

    internal sealed class SettingsForm : Form
    {
        private const string WindowTitle = "VERSUS SETTINGS";
        private readonly string _liveIniPath;
        private readonly string _bootIniPath;

        // Live renderer settings (synced immediately via live_graphics.ini)
        private int _ambientIdx = 8;    // 0.00 .. 1.50 (step 0.10)
        private int _specularIdx = 0;   // 0.00 .. 1.00 (step 0.10)
        private bool _oneBounce = true;
        private int _airIdx = 0;        // 0.0, 0.2, 0.5, 1.0, 2.0, 4.0
        private int _shadeIdx = 10;     // 0.00 .. 1.00 (step 0.10)
        private int _filterIdx = 2;     // 0=OFF, 1=MAG+BLUE, 2=ALL
        private int _floorIdx = 0;      // 0.00 .. 1.00 (step 0.10)
        private int _mipBiasIdx = 0;    // OFF, AUTO, AUTO-SOFT, -0.5, -1.0, -1.5, -2.0
        private int _alphaIdx = 2;      // 0.0, 0.5, 1.0, 2.0
        private int _sharpenIdx = 0;    // 0.0 .. 2.0 (step 0.2)
        private int _sharpenerIdx = 0;  // NIS, CAS

        // Next-start settings (saved to next_start.ini for launcher)
        private int _presetIdx = 0;     // CUSTOM, 8GB RECOMMENDED, PERFORMANCE, HIGH GI, DARK
        private int _pageIdx = 0;       // 0=LIGHTING (LIVE), 1=PICTURE, 2=PERFORMANCE
        private int _resIdx = 1;        // 1280x720, 1920x1080, 2560x1440, 3840x2160
        private int _consoleIdx = 0;    // SERIES S, SERIES X
        private int _dlssIdx = 3;       // OFF, QUALITY, BALANCED, PERFORMANCE, ULTRA PERF
        private int _frameGenIdx = 0;   // OFF, ON
        private int _fpsCapIdx = 0;     // NONE, 30, 40, 60
        private int _rtIdx = 0;         // OFF, ON (SW BVH)
        private int _waterIdx = 0;      // ON, LEAVE OUT
        private int _vramIdx = 1;       // AUTO, 6144 MB, 7168 MB, 8192 MB

        private static readonly double[] AirSteps = { 0.0, 0.2, 0.5, 1.0, 2.0, 4.0 };
        private static readonly string[] MipBiasNames = { "OFF", "AUTO", "AUTO-SOFT", "-0.5", "-1.0", "-1.5", "-2.0" };
        private static readonly double[] AlphaSteps = { 0.0, 0.5, 1.0, 2.0 };
        private static readonly string[] SharpenerNames = { "NIS", "CAS" };
        private static readonly string[] FilterNames = { "OFF", "MAG + BLUE", "ALL (+GREEN)" };
        private static readonly string[] PresetNames = { "CUSTOM", "8GB RECOMMENDED", "PERFORMANCE", "HIGH GI", "DARK / CRISP" };
        private static readonly string[] PageNames = { "LIGHTING (LIVE)", "PICTURE", "PERFORMANCE" };
        private static readonly string[] ResNames = { "1280X720", "1920X1080", "2560X1440", "3840X2160" };
        private static readonly string[] ConsoleNames = { "SERIES S", "SERIES X" };
        private static readonly string[] DlssNames = { "OFF", "QUALITY", "BALANCED", "PERFORMANCE", "ULTRA PERF" };
        private static readonly string[] FpsCapNames = { "NONE", "30 FPS", "40 FPS", "60 FPS" };
        private static readonly string[] VramNames = { "AUTO", "6144 MB", "7168 MB", "8192 MB" };

        private List<SettingRow> _rows = new List<SettingRow>();
        private int _selected = 0;
        private string _status = "CHANGES MARKED LIVE APPLY IMMEDIATELY";
        private bool _dragging;
        private Point _dragStart;

        private const int PadX = 24;
        private const int HeaderH = 74;
        private const int RowH = 30;
        private const int FooterH = 92;

        public SettingsForm()
        {
            var localApp = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
            _liveIniPath = Path.Combine(localApp, "victory", "live_graphics.ini");
            _bootIniPath = Path.Combine(localApp, "victory", "next_start.ini");

            Text = WindowTitle;
            FormBorderStyle = FormBorderStyle.None;
            StartPosition = FormStartPosition.CenterScreen;
            ClientSize = new Size(720, 680);
            BackColor = Color.FromArgb(16, 14, 27);
            DoubleBuffered = true;
            KeyPreview = true;
            TopMost = true;

            LoadLiveIni();
            RebuildRows();
        }

        private void RebuildRows()
        {
            _rows.Clear();
            _rows.Add(new SettingRow
            {
                Label = "PRESETS",
                Description = "QUICKLY APPLY A TUNED PROFILE FOR YOUR GPU AND LIGHTING PREFERENCE.",
                IsLive = true,
                GetValue = () => PresetNames[_presetIdx],
                Step = d =>
                {
                    _presetIdx = (_presetIdx + PresetNames.Length + d) % PresetNames.Length;
                    ApplyPreset(_presetIdx);
                }
            });
            _rows.Add(new SettingRow
            {
                Label = "PAGE",
                Description = "SWITCH BETWEEN LIVE LIGHTING CONTROLS, PICTURE SETTINGS, AND PERFORMANCE TUNING.",
                IsLive = false,
                GetValue = () => PageNames[_pageIdx],
                Step = d =>
                {
                    _pageIdx = (_pageIdx + PageNames.Length + d) % PageNames.Length;
                    RebuildRows();
                    _selected = 1;
                    Invalidate();
                }
            });

            if (_pageIdx == 0)
            {
                _rows.Add(new SettingRow
                {
                    Label = "AMBIENT GI STRENGTH",
                    Description = "INDIRECT GLOBAL ILLUMINATION BRIGHTNESS. LOWER FOR DEEPER SHADOWS, HIGHER FOR BRIGHTER INTERIORS.",
                    IsLive = true,
                    GetValue = () => (_ambientIdx / 10.0).ToString("0.00", CultureInfo.InvariantCulture),
                    Step = d => { _ambientIdx = Clamp(_ambientIdx + d, 0, 15); _presetIdx = 0; SaveLiveIni(); }
                });
                _rows.Add(new SettingRow
                {
                    Label = "SPECULAR REFLECTIONS",
                    Description = "STAND-IN REFLECTION STRENGTH FOR SURFACES WHOSE RAYS MISS. 0.00 = OFF (FASTEST).",
                    IsLive = true,
                    GetValue = () => (_specularIdx / 10.0).ToString("0.00", CultureInfo.InvariantCulture),
                    Step = d => { _specularIdx = Clamp(_specularIdx + d, 0, 10); _presetIdx = 0; SaveLiveIni(); }
                });
                _rows.Add(new SettingRow
                {
                    Label = "ONE-BOUNCE GI",
                    Description = "LIMITS STAND-IN GI TO ONE BOUNCE SO BRIGHT ROOMS AND LAMPS DO NOT OVEREXPOSE.",
                    IsLive = true,
                    GetValue = () => _oneBounce ? "ON" : "OFF",
                    Step = d => { _oneBounce = !_oneBounce; _presetIdx = 0; SaveLiveIni(); }
                });
                _rows.Add(new SettingRow
                {
                    Label = "AIR / VOLUMETRIC SCATTER",
                    Description = "CLAMPS VOLUMETRIC AIR/FOG SCATTERING. 0.0 = TITLE DEFAULT.",
                    IsLive = true,
                    GetValue = () => AirSteps[_airIdx].ToString("0.0", CultureInfo.InvariantCulture),
                    Step = d => { _airIdx = Clamp(_airIdx + d, 0, AirSteps.Length - 1); _presetIdx = 0; SaveLiveIni(); }
                });
                _rows.Add(new SettingRow
                {
                    Label = "CREASE SHADE (AO)",
                    Description = "AMBIENT OCCLUSION DEPTH IN CORNERS AND CREASES. 1.00 = FULL AO.",
                    IsLive = true,
                    GetValue = () => (_shadeIdx / 10.0).ToString("0.00", CultureInfo.InvariantCulture),
                    Step = d => { _shadeIdx = Clamp(_shadeIdx + d, 0, 10); _presetIdx = 0; SaveLiveIni(); }
                });
                _rows.Add(new SettingRow
                {
                    Label = "PROBE COLOR FILTER",
                    Description = "FILTERS GARBAGE PROBE COLORS (MAGENTA, DEEP BLUE, NEON GREEN) FROM INDIRECT LIGHTING.",
                    IsLive = true,
                    GetValue = () => FilterNames[_filterIdx],
                    Step = d => { _filterIdx = Clamp(_filterIdx + d, 0, 2); _presetIdx = 0; SaveLiveIni(); }
                });
                _rows.Add(new SettingRow
                {
                    Label = "ROOM AMBIENT FLOOR",
                    Description = "MINIMUM INDIRECT LIGHT FLOOR IN CLOSE-UP VIEWS SO WALLS AND FACES DO NOT GO PITCH BLACK.",
                    IsLive = true,
                    GetValue = () => (_floorIdx / 10.0).ToString("0.00", CultureInfo.InvariantCulture),
                    Step = d => { _floorIdx = Clamp(_floorIdx + d, 0, 10); _presetIdx = 0; SaveLiveIni(); }
                });
                _rows.Add(new SettingRow
                {
                    Label = "TEXTURE LOD BIAS",
                    Description = "SHARPENS TEXTURES WITH DLSS (AUTO = NVIDIA FORMULA, AUTO-SOFT = LESS SHIMMER). APPLIES TO NEW SAMPLERS.",
                    IsLive = true,
                    GetValue = () => MipBiasNames[_mipBiasIdx],
                    Step = d => { _mipBiasIdx = Clamp(_mipBiasIdx + d, 0, MipBiasNames.Length - 1); _presetIdx = 0; SaveLiveIni(); }
                });
                _rows.Add(new SettingRow
                {
                    Label = "INDOOR DUST LIMIT",
                    Description = "BOUNDS INDOOR PARTICLE AND DUST BRIGHTNESS (1.0 = RECOMMENDED, 0.0 = OFF).",
                    IsLive = true,
                    GetValue = () => AlphaSteps[_alphaIdx].ToString("0.0", CultureInfo.InvariantCulture),
                    Step = d => { _alphaIdx = Clamp(_alphaIdx + d, 0, AlphaSteps.Length - 1); _presetIdx = 0; SaveLiveIni(); }
                });
                _rows.Add(new SettingRow
                {
                    Label = "SHARPEN AMOUNT",
                    Description = "POST-DLSS SHARPENING (0.0 = OFF, 0.4-0.8 = CRISP 2K, UP TO 2.0). ZERO FPS COST.",
                    IsLive = true,
                    GetValue = () => _sharpenIdx == 0 ? "OFF" : (_sharpenIdx * 0.2).ToString("0.0", CultureInfo.InvariantCulture),
                    Step = d => { _sharpenIdx = Clamp(_sharpenIdx + d, 0, 10); _presetIdx = 0; SaveLiveIni(); }
                });
                _rows.Add(new SettingRow
                {
                    Label = "SHARPENER",
                    Description = "NIS = NVIDIA IMAGE SCALING SHARPEN (RECOMMENDED), CAS = AMD CONTRAST ADAPTIVE SHARPEN.",
                    IsLive = true,
                    GetValue = () => SharpenerNames[_sharpenerIdx],
                    Step = d => { _sharpenerIdx = 1 - _sharpenerIdx; _presetIdx = 0; SaveLiveIni(); }
                });
            }
            else if (_pageIdx == 1)
            {
                _rows.Add(new SettingRow
                {
                    Label = "RESOLUTION",
                    Description = "OUTPUT RESOLUTION FOR NEXT LAUNCH. LOWERING OUTPUT IMPROVES FPS ON 8 GB GPUS.",
                    GetValue = () => ResNames[_resIdx],
                    Step = d => { _resIdx = Clamp(_resIdx + d, 0, ResNames.Length - 1); }
                });
                _rows.Add(new SettingRow
                {
                    Label = "CONSOLE PROFILE",
                    Description = "SERIES S: LESS DETAIL, SMALLER VRAM, FASTER ON 8 GB CARDS. SERIES X: HIGHER DETAIL.",
                    GetValue = () => ConsoleNames[_consoleIdx],
                    Step = d => { _consoleIdx = (_consoleIdx + 1) % ConsoleNames.Length; }
                });
                _rows.Add(new SettingRow
                {
                    Label = "DLSS MODE",
                    Description = "INTERNAL RENDER SCALE FOR DLSS UPSCALING. PERFORMANCE / ULTRA PERF GIVE THE BIGGEST FPS GAIN.",
                    GetValue = () => DlssNames[_dlssIdx],
                    Step = d => { _dlssIdx = Clamp(_dlssIdx + d, 0, DlssNames.Length - 1); }
                });
                _rows.Add(new SettingRow
                {
                    Label = "DLSS FRAME GENERATION",
                    Description = "GENERATES INTERMEDIATE FRAMES. USES EXTRA VRAM (~1.2 GB); PAIR WITH 6144 MB BUDGET ON 8 GB GPUS.",
                    GetValue = () => _frameGenIdx == 1 ? "ON" : "OFF",
                    Step = d => { _frameGenIdx = 1 - _frameGenIdx; }
                });
                _rows.Add(new SettingRow
                {
                    Label = "RAY TRACING (SW BVH)",
                    Description = "SOFTWARE BVH RAY TRACING. OFF IS STRONGLY RECOMMENDED FOR PLAYABLE FPS.",
                    GetValue = () => _rtIdx == 1 ? "ON" : "OFF",
                    Step = d => { _rtIdx = 1 - _rtIdx; }
                });
                _rows.Add(new SettingRow
                {
                    Label = "WATER SHADERS",
                    Description = "KEEP ON WITH THE FIXED WAVE32 PROFILE. LEAVE OUT ONLY FOR DEBUGGING.",
                    GetValue = () => _waterIdx == 0 ? "ON" : "LEAVE OUT",
                    Step = d => { _waterIdx = 1 - _waterIdx; }
                });
            }
            else
            {
                _rows.Add(new SettingRow
                {
                    Label = "FRAME RATE CAP",
                    Description = "CAPS PRESENTATION FRAME RATE FOR SMOOTHER FRAME PACING.",
                    GetValue = () => FpsCapNames[_fpsCapIdx],
                    Step = d => { _fpsCapIdx = Clamp(_fpsCapIdx + d, 0, FpsCapNames.Length - 1); }
                });
                _rows.Add(new SettingRow
                {
                    Label = "VRAM BUDGET",
                    Description = "SOFT VRAM CEILING FOR 8 GB GPUS. 6144 MB PREVENTS STREAMLINE OOM WITH FRAME GEN.",
                    GetValue = () => VramNames[_vramIdx],
                    Step = d => { _vramIdx = Clamp(_vramIdx + d, 0, VramNames.Length - 1); }
                });
                _rows.Add(new SettingRow
                {
                    Label = "ALWAYS ON TOP",
                    Description = "KEEPS VERSUS SETTINGS ABOVE THE GAME WINDOW WHILE ADJUSTING LIVE SLIDERS.",
                    IsLive = true,
                    GetValue = () => TopMost ? "ON" : "OFF",
                    Step = d => { TopMost = !TopMost; }
                });
            }

            _rows.Add(new SettingRow
            {
                Label = "CLOSE",
                Description = "CLOSES THIS MENU. LIVE LIGHTING CHANGES REMAIN ACTIVE IN-GAME.",
                IsAction = true,
                ActionColor = Color.FromArgb(235, 238, 248),
                Step = d => Close()
            });
            _rows.Add(new SettingRow
            {
                Label = "SAVE FOR NEXT START",
                Description = "SAVES PICTURE AND PERFORMANCE OPTIONS TO NEXT_START.INI FOR YOUR LAUNCHER.",
                IsAction = true,
                ActionColor = Color.FromArgb(100, 210, 255),
                Step = d => SaveBootIni()
            });

            if (_selected >= _rows.Count) _selected = _rows.Count - 1;
        }

        private void ApplyPreset(int idx)
        {
            if (idx == 1) { _ambientIdx = 8; _specularIdx = 0; _oneBounce = true; _airIdx = 0; _shadeIdx = 10; _filterIdx = 2; _floorIdx = 0; }
            else if (idx == 2) { _ambientIdx = 6; _specularIdx = 0; _oneBounce = true; _airIdx = 0; _shadeIdx = 8; _filterIdx = 2; _floorIdx = 0; }
            else if (idx == 3) { _ambientIdx = 11; _specularIdx = 4; _oneBounce = true; _airIdx = 0; _shadeIdx = 10; _filterIdx = 2; _floorIdx = 3; }
            else if (idx == 4) { _ambientIdx = 4; _specularIdx = 0; _oneBounce = true; _airIdx = 0; _shadeIdx = 10; _filterIdx = 2; _floorIdx = 0; }
            SaveLiveIni();
        }

        private static int Clamp(int v, int min, int max) { return v < min ? min : (v > max ? max : v); }

        private void LoadLiveIni()
        {
            if (!File.Exists(_liveIniPath)) return;
            try
            {
                foreach (var raw in File.ReadAllLines(_liveIniPath))
                {
                    var idx = raw.IndexOf('=');
                    if (idx <= 0) continue;
                    var k = raw.Substring(0, idx).Trim();
                    var v = raw.Substring(idx + 1).Trim();
                    double d; int iv;
                    if (k == "ambient" && double.TryParse(v, NumberStyles.Float, CultureInfo.InvariantCulture, out d))
                        _ambientIdx = Clamp((int)Math.Round(d * 10.0), 0, 15);
                    else if (k == "specular" && double.TryParse(v, NumberStyles.Float, CultureInfo.InvariantCulture, out d))
                        _specularIdx = Clamp((int)Math.Round(d * 10.0), 0, 10);
                    else if (k == "once")
                        _oneBounce = v == "1" || v.Equals("true", StringComparison.OrdinalIgnoreCase);
                    else if (k == "air" && double.TryParse(v, NumberStyles.Float, CultureInfo.InvariantCulture, out d))
                    {
                        int best = 0; double bestDiff = 999;
                        for (int i = 0; i < AirSteps.Length; i++)
                        {
                            var diff = Math.Abs(AirSteps[i] - d);
                            if (diff < bestDiff) { bestDiff = diff; best = i; }
                        }
                        _airIdx = best;
                    }
                    else if (k == "shade" && double.TryParse(v, NumberStyles.Float, CultureInfo.InvariantCulture, out d))
                        _shadeIdx = Clamp((int)Math.Round(d * 10.0), 0, 10);
                    else if (k == "filter" && int.TryParse(v, out iv))
                        _filterIdx = Clamp(iv, 0, 2);
                    else if (k == "floor" && double.TryParse(v, NumberStyles.Float, CultureInfo.InvariantCulture, out d))
                        _floorIdx = Clamp((int)Math.Round(d * 10.0), 0, 10);
                }
            }
            catch { }
        }

        private void SaveLiveIni()
        {
            try
            {
                var dir = Path.GetDirectoryName(_liveIniPath);
                if (!string.IsNullOrEmpty(dir)) Directory.CreateDirectory(dir);
                File.WriteAllLines(_liveIniPath, new[]
                {
                    "# Versus live graphics settings (auto-reloaded by victory.exe)",
                    "ambient=" + (_ambientIdx / 10.0).ToString("0.00", CultureInfo.InvariantCulture),
                    "specular=" + (_specularIdx / 10.0).ToString("0.00", CultureInfo.InvariantCulture),
                    "once=" + (_oneBounce ? "1" : "0"),
                    "air=" + AirSteps[_airIdx].ToString("0.0", CultureInfo.InvariantCulture),
                    "shade=" + (_shadeIdx / 10.0).ToString("0.00", CultureInfo.InvariantCulture),
                    "filter=" + _filterIdx.ToString(CultureInfo.InvariantCulture),
                    "floor=" + (_floorIdx / 10.0).ToString("0.00", CultureInfo.InvariantCulture),
                    "mip_bias=" + MipBiasNames[_mipBiasIdx].ToLowerInvariant(),
                    "alpha=" + AlphaSteps[_alphaIdx].ToString("0.0", CultureInfo.InvariantCulture),
                    "sharpen=" + (_sharpenIdx * 0.2).ToString("0.0", CultureInfo.InvariantCulture),
                    "sharpener=" + SharpenerNames[_sharpenerIdx].ToLowerInvariant()
                });
                _status = "APPLIED LIVE AT " + DateTime.Now.ToString("HH:mm:ss");
            }
            catch (Exception ex) { _status = "ERROR: " + ex.Message; }
            Invalidate();
        }

        private void SaveBootIni()
        {
            try
            {
                var dir = Path.GetDirectoryName(_bootIniPath);
                if (!string.IsNullOrEmpty(dir)) Directory.CreateDirectory(dir);
                File.WriteAllLines(_bootIniPath, new[]
                {
                    "# Versus next-start settings",
                    "resolution=" + ResNames[_resIdx],
                    "console=" + ConsoleNames[_consoleIdx],
                    "dlss=" + DlssNames[_dlssIdx],
                    "framegen=" + _frameGenIdx,
                    "fps_cap=" + FpsCapNames[_fpsCapIdx],
                    "rt=" + _rtIdx,
                    "water_leave_out=" + _waterIdx,
                    "vram_budget=" + VramNames[_vramIdx]
                });
                _status = "SAVED FOR NEXT START AT " + DateTime.Now.ToString("HH:mm:ss");
            }
            catch (Exception ex) { _status = "ERROR: " + ex.Message; }
            Invalidate();
        }

        protected override void OnKeyDown(KeyEventArgs e)
        {
            base.OnKeyDown(e);
            if (e.KeyCode == Keys.Escape || e.KeyCode == Keys.F8) { Close(); return; }
            if (e.KeyCode == Keys.Up) { _selected = (_selected + _rows.Count - 1) % _rows.Count; Invalidate(); }
            else if (e.KeyCode == Keys.Down) { _selected = (_selected + 1) % _rows.Count; Invalidate(); }
            else if (e.KeyCode == Keys.Left && !_rows[_selected].IsAction) { _rows[_selected].Step(-1); Invalidate(); }
            else if (e.KeyCode == Keys.Right && !_rows[_selected].IsAction) { _rows[_selected].Step(1); Invalidate(); }
            else if (e.KeyCode == Keys.Enter) { _rows[_selected].Step(1); Invalidate(); }
        }

        protected override void OnMouseDown(MouseEventArgs e)
        {
            base.OnMouseDown(e);
            if (e.Y < HeaderH)
            {
                _dragging = true;
                _dragStart = e.Location;
                return;
            }
            int idx = (e.Y - HeaderH) / RowH;
            if (idx >= 0 && idx < _rows.Count)
            {
                _selected = idx;
                var row = _rows[idx];
                if (row.IsAction) row.Step(0);
                else if (e.X >= 360 && e.X < 470) row.Step(-1);
                else if (e.X >= 470) row.Step(1);
                else row.Step(1);
                Invalidate();
            }
        }

        protected override void OnMouseMove(MouseEventArgs e)
        {
            base.OnMouseMove(e);
            if (_dragging)
            {
                Location = new Point(Location.X + e.X - _dragStart.X, Location.Y + e.Y - _dragStart.Y);
                return;
            }
            int idx = (e.Y - HeaderH) / RowH;
            if (idx >= 0 && idx < _rows.Count && idx != _selected)
            {
                _selected = idx;
                Invalidate();
            }
        }

        protected override void OnMouseUp(MouseEventArgs e)
        {
            base.OnMouseUp(e);
            _dragging = false;
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            var g = e.Graphics;
            g.TextRenderingHint = System.Drawing.Text.TextRenderingHint.ClearTypeGridFit;

            // Top neon gradient bar (pink -> cyan)
            using (var grad = new LinearGradientBrush(new Rectangle(0, 0, ClientSize.Width, 4),
                Color.FromArgb(245, 95, 165), Color.FromArgb(80, 215, 255), 0f))
            {
                g.FillRectangle(grad, 0, 0, ClientSize.Width, 4);
            }

            // Outer subtle border
            using (var pen = new Pen(Color.FromArgb(42, 38, 66)))
                g.DrawRectangle(pen, 0, 4, ClientSize.Width - 1, ClientSize.Height - 5);

            // Header
            using (var fTitle = new Font("Consolas", 14f, FontStyle.Bold))
            using (var fSub = new Font("Consolas", 8.5f))
            using (var bWhite = new SolidBrush(Color.FromArgb(242, 244, 252)))
            using (var bMuted = new SolidBrush(Color.FromArgb(148, 152, 178)))
            {
                g.DrawString("VERSUS SETTINGS", fTitle, bWhite, PadX, 16);
                g.DrawString("UP/DOWN PICK   LEFT/RIGHT CHANGE   ENTER/CLICK APPLIES", fSub, bMuted, PadX, 42);
                var closeHint = "F8 OR ESC CLOSES";
                var sz = g.MeasureString(closeHint, fSub);
                g.DrawString(closeHint, fSub, bMuted, ClientSize.Width - PadX - sz.Width, 20);
            }

            // Rows
            using (var fRow = new Font("Consolas", 10f, FontStyle.Bold))
            using (var fBadge = new Font("Consolas", 8.5f, FontStyle.Bold))
            using (var bSelBg = new SolidBrush(Color.FromArgb(34, 28, 58)))
            using (var bAccent = new SolidBrush(Color.FromArgb(245, 95, 165)))
            using (var bText = new SolidBrush(Color.FromArgb(228, 232, 246)))
            using (var bVal = new SolidBrush(Color.FromArgb(105, 205, 255)))
            using (var bPageVal = new SolidBrush(Color.FromArgb(245, 110, 170)))
            using (var bLive = new SolidBrush(Color.FromArgb(85, 235, 175)))
            {
                for (int i = 0; i < _rows.Count; i++)
                {
                    int y = HeaderH + i * RowH;
                    var row = _rows[i];
                    if (i == _selected)
                    {
                        g.FillRectangle(bSelBg, 10, y, ClientSize.Width - 20, RowH);
                        g.FillRectangle(bAccent, 10, y, 4, RowH);
                    }

                    if (row.IsAction)
                    {
                        using (var bAct = new SolidBrush(row.ActionColor))
                            g.DrawString(row.Label, fRow, bAct, PadX, y + 6);
                    }
                    else
                    {
                        g.DrawString(row.Label, fRow, bText, PadX, y + 6);
                        var valStr = "< " + row.GetValue() + " >";
                        var brush = (row.Label == "PAGE") ? bPageVal : bVal;
                        g.DrawString(valStr, fRow, brush, 370, y + 6);
                        if (row.IsLive)
                        {
                            var sz = g.MeasureString("LIVE", fBadge);
                            g.DrawString("LIVE", fBadge, bLive, ClientSize.Width - PadX - sz.Width, y + 7);
                        }
                    }
                }
            }

            // Footer description box
            int fy = ClientSize.Height - FooterH;
            using (var pen = new Pen(Color.FromArgb(42, 38, 66)))
                g.DrawLine(pen, PadX, fy, ClientSize.Width - PadX, fy);

            using (var fDesc = new Font("Consolas", 8.5f))
            using (var bDesc = new SolidBrush(Color.FromArgb(125, 195, 240)))
            using (var bStat = new SolidBrush(Color.FromArgb(240, 175, 95)))
            using (var bBrand = new SolidBrush(Color.FromArgb(110, 114, 140)))
            {
                var descRect = new RectangleF(PadX, fy + 10, ClientSize.Width - PadX * 2, 36);
                g.DrawString(_rows[_selected].Description, fDesc, bDesc, descRect);
                g.DrawString(_status, fDesc, bStat, PadX, fy + 48);
                g.DrawString("GITHUB.COM/MREVILGAMER/VERSUS", fDesc, bBrand, PadX, fy + 68);
            }
        }

        [STAThread]
        private static void Main()
        {
            bool createdNew;
            using (var mutex = new Mutex(true, "Local\\VersusGraphicsStudioMutex", out createdNew))
            {
                if (!createdNew)
                {
                    var hWnd = Native.FindWindow(null, WindowTitle);
                    if (hWnd != IntPtr.Zero)
                    {
                        Native.ShowWindow(hWnd, Native.SW_RESTORE);
                        Native.SetForegroundWindow(hWnd);
                    }
                    return;
                }
                Application.EnableVisualStyles();
                Application.SetCompatibleTextRenderingDefault(false);
                Application.Run(new SettingsForm());
            }
        }
    }
}
