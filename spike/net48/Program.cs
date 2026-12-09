// SnapTrans Spike — C# (.NET 10 / net48 shared)
// 划词翻译选型原型：托盘常驻 + 全局热键 + 两级取词(UI Automation 优先 / 剪贴板兜底)
// + 文本预处理 + Google 免 Key 翻译 + 光标旁浮窗。
// 同一份源码同时用于 net10.0-windows 与 net48 两个工程，因此只使用 C# 7.3 语法：
// 不用 switch 表达式 / 可空引用类型 / 顶层语句 / using 声明式简写。
using System;
using System.Drawing;
using System.IO;
using System.Net;
using System.Net.Http;
using System.Runtime.InteropServices;
using System.Runtime.Serialization.Json;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Automation;
using System.Windows.Automation.Text;
using System.Windows.Forms;

namespace SnapTrans
{
    internal static class Program
    {
        [STAThread]
        private static void Main()
        {
            // net48 默认 TLS 版本偏低，Google 翻译接口要求 TLS 1.2，显式打开（net10 下无害）
            try { ServicePointManager.SecurityProtocol = ServicePointManager.SecurityProtocol | SecurityProtocolType.Tls12; }
            catch { /* 极少数环境不支持时保持默认 */ }

            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            // 无主窗口：只跑一个 ApplicationContext（托盘 + 热键 + 浮窗都在里面）
            Application.Run(new AppContext());
        }
    }

    /// <summary>
    /// 应用上下文：持有托盘图标、热键消息窗口与浮窗，串起“热键 → 取词 → 翻译 → 显示”流程。
    /// 所有回调都发生在 WinForms UI 线程（STA），满足 UI Automation 与剪贴板的线程要求。
    /// </summary>
    internal sealed class AppContext : ApplicationContext
    {
        private const int HotkeyTranslateId = 1;
        private const int HotkeyExitId = 2;

        private readonly NotifyIcon _tray;
        private readonly HotkeyWindow _hotkeys;
        private PopupForm _popup;
        private bool _busy;      // 翻译进行中防重入
        private int _requestId;  // 异步结果回写时的代次校验，防止旧结果覆盖新浮窗

        public AppContext()
        {
            // 托盘图标与右键菜单：按规格只有“退出”一项；双击托盘不做任何动作（不挂 DoubleClick 事件）
            var menu = new ContextMenuStrip();
            menu.Items.Add("退出", null, (s, e) => ExitApp());

            _tray = new NotifyIcon
            {
                Icon = SystemIcons.Application,
                Text = "SnapTrans Spike",
                Visible = true,
                ContextMenuStrip = menu
            };

            // 隐藏的仅消息窗口，用来接收 WM_HOTKEY
            _hotkeys = new HotkeyWindow();
            _hotkeys.HotkeyPressed += OnHotkey;

            bool okTranslate = NativeMethods.RegisterHotKey(_hotkeys.Handle, HotkeyTranslateId,
                NativeMethods.MOD_CONTROL | NativeMethods.MOD_ALT | NativeMethods.MOD_NOREPEAT, (uint)Keys.T);
            NativeMethods.RegisterHotKey(_hotkeys.Handle, HotkeyExitId,
                NativeMethods.MOD_CONTROL | NativeMethods.MOD_ALT | NativeMethods.MOD_NOREPEAT, (uint)Keys.Q);
            if (!okTranslate)
            {
                _tray.ShowBalloonTip(3000, "SnapTrans", "Ctrl+Alt+T 注册失败，热键可能已被其他程序占用。", ToolTipIcon.Warning);
            }
        }

        private void OnHotkey(int id)
        {
            if (id == HotkeyExitId)
            {
                ExitApp();
                return;
            }
            if (id != HotkeyTranslateId || _busy) return;

            // 浮窗还开着时再按热键 = 关掉它（此时焦点在浮窗上，取词也取不到源应用选区）
            if (_popup != null && !_popup.IsDisposed && _popup.Visible)
            {
                _popup.Close();
                return;
            }

            // 关键顺序：必须先取词、再显示浮窗。浮窗一旦激活，前台焦点就变了，
            // UI Automation 的 FocusedElement 与剪贴板模拟都会打偏。
            string raw = CaptureSelection();
            string text = TextPreprocessor.Process(raw);
            if (string.IsNullOrEmpty(text))
            {
                ShowPopup("（未获取到选中文本）", "没有读取到选中文字。请先在目标应用里选中文本，再按 Ctrl+Alt+T。", Control.MousePosition);
                return;
            }

            _busy = true;
            int requestId = ++_requestId;
            ShowPopup(text, "翻译中…", Control.MousePosition);
            TranslateAsync(text, requestId);
        }

        /// <summary>两级取词：先 UI Automation，失败再走剪贴板兜底。</summary>
        private string CaptureSelection()
        {
            string text = CaptureViaUIAutomation();
            if (!string.IsNullOrWhiteSpace(text)) return text;
            return CaptureViaClipboard();
        }

        /// <summary>
        /// 第 1 级：UI Automation 读当前焦点元素的选区，不碰剪贴板、不模拟按键。
        /// 浏览器 / Office / 多数现代应用都支持；不支持时返回 null 交给兜底。
        /// </summary>
        private string CaptureViaUIAutomation()
        {
            try
            {
                AutomationElement el = AutomationElement.FocusedElement;
                if (el == null) return null;

                object patternObj = null;
                if (!el.TryGetCurrentPattern(TextPattern.Pattern, out patternObj)) return null;
                TextPattern pattern = patternObj as TextPattern;
                if (pattern == null) return null;

                TextPatternRange[] ranges = pattern.GetSelection();
                if (ranges == null) return null;
                foreach (TextPatternRange range in ranges)
                {
                    string t = range.GetText(-1);
                    if (!string.IsNullOrWhiteSpace(t)) return t;
                }
                return null;
            }
            catch
            {
                // 元素失效 / 目标应用未实现 UIA 等情况一律回退到剪贴板法
                return null;
            }
        }

        /// <summary>
        /// 第 2 级（兜底）：模拟 Ctrl+C 取词，取完把原剪贴板内容还原。
        /// 终端窗口（类名黑名单）直接跳过——在终端里发 Ctrl+C 会打断正在运行的命令。
        /// </summary>
        private string CaptureViaClipboard()
        {
            if (IsForegroundTerminal()) return null;

            // 保存原剪贴板：文本直接存字符串；非文本存 IDataObject 引用，事后尽力还原
            string savedText = null;
            IDataObject savedObject = null;
            try
            {
                if (Clipboard.ContainsText()) savedText = Clipboard.GetText();
                else savedObject = Clipboard.GetDataObject();
            }
            catch { /* 剪贴板被其他程序占用时放弃保存，继续取词 */ }

            string result = null;
            try
            {
                try { Clipboard.Clear(); } catch { /* 清空失败不致命，Ctrl+C 会覆盖 */ }
                SimulateCtrlC();
                Thread.Sleep(120); // 等目标应用处理复制（本线程短暂阻塞，Spike 可接受）
                if (Clipboard.ContainsText()) result = Clipboard.GetText();
            }
            catch
            {
                result = null;
            }
            finally
            {
                // 还原原剪贴板内容
                try
                {
                    if (savedText != null) Clipboard.SetText(savedText);
                    else if (savedObject != null) Clipboard.SetDataObject(savedObject, true);
                    else Clipboard.Clear();
                }
                catch { /* 还原失败不影响翻译结果，忽略 */ }
            }
            return result;
        }

        private bool IsForegroundTerminal()
        {
            IntPtr hwnd = NativeMethods.GetForegroundWindow();
            if (hwnd == IntPtr.Zero) return false;
            var sb = new StringBuilder(256);
            if (NativeMethods.GetClassName(hwnd, sb, sb.Capacity) == 0) return false;
            string className = sb.ToString();
            return className == "ConsoleWindowClass"               // cmd / PowerShell 传统控制台
                || className == "CASCADIA_HOSTING_WINDOW_CLASS";   // Windows Terminal
        }

        private void SimulateCtrlC()
        {
            const uint KeyUp = 0x0002;
            const byte VkControl = 0x11;
            const byte VkMenu = 0x12; // Alt
            const byte VkC = 0x43;
            // 热键是 Ctrl+Alt+T，用户此刻多半还按着 Alt；先把 Alt 松开，
            // 否则发出去的是 Ctrl+Alt+C，目标应用不会当作复制。
            NativeMethods.keybd_event(VkMenu, 0, KeyUp, UIntPtr.Zero);
            NativeMethods.keybd_event(VkControl, 0, 0, UIntPtr.Zero);
            NativeMethods.keybd_event(VkC, 0, 0, UIntPtr.Zero);
            NativeMethods.keybd_event(VkC, 0, KeyUp, UIntPtr.Zero);
            NativeMethods.keybd_event(VkControl, 0, KeyUp, UIntPtr.Zero);
        }

        private void ShowPopup(string source, string translation, Point cursorPos)
        {
            if (_popup == null || _popup.IsDisposed) _popup = new PopupForm();
            _popup.ShowFor(source, translation, cursorPos);
        }

        private async void TranslateAsync(string text, int requestId)
        {
            try
            {
                string result = await GoogleTranslator.TranslateAsync(text);
                if (requestId != _requestId) return; // 已有更新的请求，丢弃旧结果
                if (_popup != null && !_popup.IsDisposed && _popup.Visible)
                    _popup.SetTranslation(result);
            }
            catch (Exception ex)
            {
                if (requestId == _requestId && _popup != null && !_popup.IsDisposed && _popup.Visible)
                    _popup.SetTranslation("翻译失败：" + ex.Message);
            }
            finally
            {
                if (requestId == _requestId) _busy = false;
            }
        }

        private void ExitApp()
        {
            _tray.Visible = false; // 先藏图标，避免退出后托盘残留幽灵图标
            ExitThread();
        }

        protected override void Dispose(bool disposing)
        {
            if (disposing)
            {
                NativeMethods.UnregisterHotKey(_hotkeys.Handle, HotkeyTranslateId);
                NativeMethods.UnregisterHotKey(_hotkeys.Handle, HotkeyExitId);
                _hotkeys.Dispose();
                _tray.Dispose();
                if (_popup != null && !_popup.IsDisposed) _popup.Dispose();
            }
            base.Dispose(disposing);
        }
    }

    /// <summary>隐藏的仅消息窗口（HWND_MESSAGE 父窗口），只负责把 WM_HOTKEY 转成事件。</summary>
    internal sealed class HotkeyWindow : NativeWindow, IDisposable
    {
        private const int WmHotkey = 0x0312;

        public event Action<int> HotkeyPressed;

        public HotkeyWindow()
        {
            var cp = new CreateParams();
            cp.Parent = new IntPtr(-3); // HWND_MESSAGE
            CreateHandle(cp);
        }

        protected override void WndProc(ref Message m)
        {
            if (m.Msg == WmHotkey)
            {
                Action<int> handler = HotkeyPressed;
                if (handler != null) handler(m.WParam.ToInt32());
            }
            base.WndProc(ref m);
        }

        public void Dispose()
        {
            DestroyHandle();
        }
    }

    /// <summary>
    /// 光标旁浮窗：无边框、置顶、不进任务栏。
    /// 关闭方式：Esc、失去激活（Deactivate）、右上角 × 按钮。
    /// </summary>
    internal sealed class PopupForm : Form
    {
        private const int PopupWidth = 380;
        private const int MaxPopupHeight = 420;
        private const int PadX = 12;

        private readonly Label _sourceLabel;
        private readonly TextBox _translationBox;
        private readonly Button _closeButton;

        public PopupForm()
        {
            FormBorderStyle = FormBorderStyle.None;
            ShowInTaskbar = false;
            TopMost = true;
            StartPosition = FormStartPosition.Manual;
            KeyPreview = true;
            BackColor = Color.White;
            Width = PopupWidth;

            _sourceLabel = new Label
            {
                AutoSize = false,
                ForeColor = Color.FromArgb(120, 120, 120),
                Font = new Font("Microsoft YaHei UI", 9f),
                Text = string.Empty
            };

            _translationBox = new TextBox
            {
                Multiline = true,
                ReadOnly = true,
                BorderStyle = BorderStyle.None,
                BackColor = Color.White,
                Font = new Font("Microsoft YaHei UI", 10.5f),
                WordWrap = true,
                TabStop = false,
                Text = string.Empty
            };

            _closeButton = new Button
            {
                Text = "×",
                FlatStyle = FlatStyle.Flat,
                Size = new Size(24, 24),
                ForeColor = Color.Gray,
                TabStop = false
            };
            _closeButton.FlatAppearance.BorderSize = 0;
            _closeButton.Click += (s, e) => Close();

            Controls.Add(_sourceLabel);
            Controls.Add(_translationBox);
            Controls.Add(_closeButton);

            KeyDown += (s, e) =>
            {
                if (e.KeyCode == Keys.Escape) Close();
            };
            Deactivate += (s, e) => Close();
        }

        // Show() 本身不抢焦点；显示后由 ShowFor 显式 Activate() 一次。
        protected override bool ShowWithoutActivation
        {
            get { return true; }
        }

        protected override CreateParams CreateParams
        {
            get
            {
                CreateParams cp = base.CreateParams;
                cp.ExStyle = cp.ExStyle | 0x00000080; // WS_EX_TOOLWINDOW：不进 Alt+Tab 列表
                // 注意：没有加 WS_EX_NOACTIVATE(0x08000000)。它会让窗口永远无法激活，
                // 本 Spike 采用“显示后 Activate 一次”的简化方案，Esc 与 Deactivate 关闭都依赖激活，
                // 两者冲突，故只保留 TOOLWINDOW。若日后要真·无激活浮窗，改为定时器轮询 GetAsyncKeyState 检测 Esc。
                return cp;
            }
        }

        public void ShowFor(string source, string translation, Point cursorPos)
        {
            _sourceLabel.Text = source;
            _translationBox.Text = translation;
            ResizeToContent();
            PositionNear(cursorPos);
            if (!Visible) Show();
            // 取词在浮窗显示前已完成（焦点当时还在源应用），此刻激活浮窗可接受；
            // 激活后 Esc(KeyDown) 与点回原应用(Deactivate) 才能正常关闭浮窗。
            Activate();
            BringToFront();
        }

        public void SetTranslation(string translation)
        {
            _translationBox.Text = translation;
            ResizeToContent();
            ClampToWorkingArea();
        }

        /// <summary>按文本量估算高度排版：原文最多约 90px，译文最多占满 420px 总高后出滚动条。</summary>
        private void ResizeToContent()
        {
            int innerWidth = PopupWidth - PadX * 2;
            int sourceH = MeasureHeight(_sourceLabel.Text, _sourceLabel.Font, innerWidth, 90);
            int translationH = MeasureHeight(_translationBox.Text, _translationBox.Font, innerWidth, 300);

            _sourceLabel.SetBounds(PadX, 10, innerWidth, sourceH);
            _translationBox.SetBounds(PadX, 10 + sourceH + 6, innerWidth, translationH);
            _closeButton.Location = new Point(PopupWidth - 28, 6);

            int total = 10 + sourceH + 6 + translationH + 12;
            if (total > MaxPopupHeight)
            {
                total = MaxPopupHeight;
                _translationBox.Height = MaxPopupHeight - (10 + sourceH + 6) - 12;
                _translationBox.ScrollBars = ScrollBars.Vertical;
            }
            else
            {
                _translationBox.ScrollBars = ScrollBars.None;
            }
            Height = total;
        }

        private static int MeasureHeight(string text, Font font, int width, int maxHeight)
        {
            if (string.IsNullOrEmpty(text)) return font.Height;
            Size size = TextRenderer.MeasureText(text, font, new Size(width, int.MaxValue),
                TextFormatFlags.WordBreak | TextFormatFlags.TextBoxControl);
            int h = size.Height + 2;
            if (h < font.Height) h = font.Height;
            return h > maxHeight ? maxHeight : h;
        }

        /// <summary>定位在光标右下；超出工作区时翻到光标左/上，最后再钳制进工作区。</summary>
        private void PositionNear(Point p)
        {
            Rectangle wa = Screen.FromPoint(p).WorkingArea;
            int x = p.X + 12;
            int y = p.Y + 16;
            if (x + Width > wa.Right) x = p.X - Width - 12;
            if (y + Height > wa.Bottom) y = p.Y - Height - 12;
            if (x < wa.Left) x = wa.Left + 2;
            if (y < wa.Top) y = wa.Top + 2;
            if (x + Width > wa.Right) x = wa.Right - Width - 2;
            if (y + Height > wa.Bottom) y = wa.Bottom - Height - 2;
            Location = new Point(x, y);
        }

        private void ClampToWorkingArea()
        {
            Rectangle wa = Screen.FromControl(this).WorkingArea;
            int x = Location.X;
            int y = Location.Y;
            if (x + Width > wa.Right) x = wa.Right - Width - 2;
            if (y + Height > wa.Bottom) y = wa.Bottom - Height - 2;
            if (x < wa.Left) x = wa.Left + 2;
            if (y < wa.Top) y = wa.Top + 2;
            Location = new Point(x, y);
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            base.OnPaint(e);
            // 无边框窗口手动描一圈浅灰边框，便于和背景区分
            using (var pen = new Pen(Color.FromArgb(190, 190, 190)))
            {
                e.Graphics.DrawRectangle(pen, 0, 0, Width - 1, Height - 1);
            }
        }
    }

    /// <summary>学术模式简化版文本预处理：修 PDF 复制出来的断行问题。</summary>
    internal static class TextPreprocessor
    {
        public static string Process(string text)
        {
            if (string.IsNullOrEmpty(text)) return string.Empty;
            // 行尾连字符 + 下一行小写字母开头：是排版断词，去掉连字符和换行直接拼
            // 例："informa-\ntion" -> "information"
            text = Regex.Replace(text, "-[ \t]*\r?\n[ \t]*(?=[a-z])", string.Empty);
            // 其余换行一律变空格（PDF 每行行尾的硬换行）
            text = Regex.Replace(text, "\r?\n", " ");
            // 压缩连续空白
            text = Regex.Replace(text, "[ \t]+", " ");
            return text.Trim();
        }
    }

    /// <summary>
    /// 免 Key 翻译：Google translate_a/single 非官方接口（client=gtx）。
    /// 返回 JSON 形如 [[["译文段1","原文段1",...],["译文段2",...]], "en", ...]，
    /// 用 DataContractJsonSerializer 解析成 object[] 对象图（net48 与 net10 都有，无需第三方包），
    /// 递归拼接 result[0] 每个子数组的 [0] 字符串即为完整译文。
    /// </summary>
    internal static class GoogleTranslator
    {
        private static readonly HttpClient Http = new HttpClient { Timeout = TimeSpan.FromSeconds(5) };

        static GoogleTranslator()
        {
            // 带一个常见 UA，降低被接口拒绝的概率
            Http.DefaultRequestHeaders.UserAgent.ParseAdd("Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
        }

        public static async Task<string> TranslateAsync(string text)
        {
            // 接口对超长文本不友好，Spike 阶段直接截断
            if (text.Length > 1800) text = text.Substring(0, 1800);

            string url = "https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl=zh-CN&dt=t&q="
                + Uri.EscapeDataString(text);
            string json = await Http.GetStringAsync(url);

            using (var ms = new MemoryStream(Encoding.UTF8.GetBytes(json)))
            {
                var serializer = new DataContractJsonSerializer(typeof(object));
                object root = serializer.ReadObject(ms);
                return ExtractTranslation(root);
            }
        }

        private static string ExtractTranslation(object root)
        {
            var sb = new StringBuilder();
            object[] rootArray = root as object[];
            if (rootArray == null || rootArray.Length == 0) return string.Empty;
            object[] segments = rootArray[0] as object[];
            if (segments == null) return string.Empty;
            foreach (object segment in segments)
            {
                object[] segmentArray = segment as object[];
                if (segmentArray == null || segmentArray.Length == 0) continue;
                string piece = segmentArray[0] as string;
                if (piece != null) sb.Append(piece);
            }
            return sb.ToString();
        }
    }

    internal static class NativeMethods
    {
        public const uint MOD_ALT = 0x0001;
        public const uint MOD_CONTROL = 0x0002;
        public const uint MOD_NOREPEAT = 0x4000;

        [DllImport("user32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        public static extern bool RegisterHotKey(IntPtr hWnd, int id, uint fsModifiers, uint vk);

        [DllImport("user32.dll", SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        public static extern bool UnregisterHotKey(IntPtr hWnd, int id);

        [DllImport("user32.dll")]
        public static extern IntPtr GetForegroundWindow();

        [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        public static extern int GetClassName(IntPtr hWnd, StringBuilder lpClassName, int nMaxCount);

        [DllImport("user32.dll")]
        public static extern void keybd_event(byte bVk, byte bScan, uint dwFlags, UIntPtr dwExtraInfo);
    }
}
