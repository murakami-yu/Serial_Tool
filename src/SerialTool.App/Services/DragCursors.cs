using System.IO;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace SerialTool.App.Services;

/// <summary>
/// 侧栏卡片拖拽专用矢量手套光标对（C22 双色袖扣白手套：蓝腕带 + 白扣）。
/// <see cref="Grab"/> 为扇形五指张开白手套（✋），<see cref="Grabbing"/> 为四指微曲握拳白手套（✊）。
/// 按系统原生光标尺寸（SM_CXCURSOR，32~64px）矢量栅格化并编码为 32-bit BGRA .cur 流，
/// 避免高 DPI 缩放模糊；若创建失败则安全回退至 <see cref="Cursors.Hand"/>。
/// </summary>
public static class DragCursors
{
    private const int SM_CXCURSOR = 13;

    // C22 扇形五指张开 / 握拳轮廓与指缝矢量路径（32×32 逻辑坐标系）
    private static readonly Geometry FanOpenGeom = ParseFrozen(
        "M10.6,19.1 C8.8,17.7 7.1,15.6 6.3,14.5 C5.6,13.5 6.4,12.1 7.6,12.4 " +
        "C8.7,12.7 9.8,13.9 10.9,15.0 L9.7,8.8 C9.5,7.5 11.4,7.0 11.9,8.3 " +
        "L13.3,13.2 L13.7,6.7 C13.8,5.5 15.9,5.5 16.0,6.7 L16.2,12.9 " +
        "L17.5,7.6 C17.8,6.4 19.8,6.9 19.5,8.1 L18.8,13.7 L20.6,10.4 " +
        "C21.1,9.3 22.9,10.0 22.4,11.2 L21.2,17.8 C20.8,21.1 19.8,23.6 18.6,24.8 " +
        "L12.2,24.8 C11.3,23.5 10.9,21.5 10.6,19.1 Z");

    private static readonly Geometry FanFistGeom = ParseFrozen(
        "M10.2,19.1 C8.5,17.7 8.1,15.6 9.1,14.3 C9.8,13.4 10.9,13.7 11.4,14.7 " +
        "L11.4,12.5 C11.4,11.4 12.2,10.8 13.1,11.0 C13.7,11.1 14.0,11.6 14.1,12.1 " +
        "L14.1,11.2 C14.1,10.2 15.0,9.7 15.9,9.9 C16.5,10.1 16.8,10.6 16.8,11.2 " +
        "L16.8,11.7 C16.8,10.8 17.7,10.2 18.6,10.5 C19.2,10.7 19.5,11.2 19.5,11.9 " +
        "L19.5,13.1 C19.5,12.2 20.4,11.7 21.2,12.0 C21.8,12.2 22.1,12.8 22.1,13.5 " +
        "L22.1,17.5 C22.1,20.9 20.3,23.5 18.7,24.5 L12.7,24.5 C11.5,23.2 10.7,21.3 10.2,19.1 Z");

    private static readonly Geometry FanSeamOpenGeom = ParseFrozen(
        "M13.3,13.2 V14.5 M16.2,12.9 V14.4 M18.8,13.7 V14.9");

    private static readonly Geometry FanSeamFistGeom = ParseFrozen(
        "M14.1,12.2 V15.1 M16.8,11.6 V15.0 M19.5,12.5 V15.2 M11.4,14.7 C11.8,16.1 12.2,17.1 12.9,17.8");

    private static readonly Rect CuffRect = new(11.8, 23.7, 7.2, 2.8);
    private static readonly Point CuffDotCenter = new(17.3, 25.1);

    private static readonly SolidColorBrush ShadowFarBrush = FreezeBrush(Color.FromArgb(0x10, 0x00, 0x00, 0x00));
    private static readonly SolidColorBrush ShadowNearBrush = FreezeBrush(Color.FromArgb(0x22, 0x00, 0x00, 0x00));
    private static readonly SolidColorBrush CuffBrush = FreezeBrush(Color.FromRgb(0x00, 0x7A, 0xFF));
    private static readonly SolidColorBrush OutlineBrush = FreezeBrush(Color.FromRgb(0x18, 0x18, 0x1B));

    private static readonly Pen PalmOutlinePen = FreezePen(OutlineBrush, 1.2);
    private static readonly Pen FineOutlinePen = FreezePen(OutlineBrush, 0.95);

    private static readonly object SyncLock = new();
    private static bool _initialized;
    private static Cursor _grab = Cursors.Hand;
    private static Cursor _grabbing = Cursors.Hand;
    private static bool _isCustomLoaded;

    /// <summary>悬停可拖拽卡片顶栏时的张开白手套光标（✋）。</summary>
    public static Cursor Grab
    {
        get
        {
            EnsureLoaded();
            return _grab;
        }
    }

    /// <summary>按下并拖动卡片时的握拳白手套光标（✊）。</summary>
    public static Cursor Grabbing
    {
        get
        {
            EnsureLoaded();
            return _grabbing;
        }
    }

    /// <summary>两枚自定义矢量手套光标是否均已成功加载（未回退到系统手型光标）。</summary>
    public static bool IsCustomLoaded
    {
        get
        {
            EnsureLoaded();
            return _isCustomLoaded;
        }
    }

    /// <summary>将 C22 张开手掌（<paramref name="grabbing"/>=false）或握拳（true）双色袖扣白手套渲染为透明背景位图。</summary>
    public static RenderTargetBitmap RenderCursorBitmap(bool grabbing, int size)
    {
        size = Math.Clamp(size, 16, 256);
        var scale = size / 32.0;

        var dv = new DrawingVisual();
        using (var dc = dv.RenderOpen())
        {
            dc.PushTransform(new ScaleTransform(scale, scale));
            // 0.86 比例对齐 Windows 原生指针视觉体量（约 18.1 / 32 高度），消除肥厚感
            dc.PushTransform(new ScaleTransform(0.86, 0.86, centerX: 16.0, centerY: 15.2));
            DrawGloveC22(dc, grabbing);
            dc.Pop();
            dc.Pop();
        }

        var rtb = new RenderTargetBitmap(size, size, 96, 96, PixelFormats.Pbgra32);
        rtb.Render(dv);
        rtb.Freeze();
        return rtb;
    }

    private static void EnsureLoaded()
    {
        if (_initialized) return;
        lock (SyncLock)
        {
            if (_initialized) return;
            _initialized = true;

            try
            {
                var size = ResolveNativeCursorSize();
                var grab = BuildCursor(grabbing: false, size);
                var grabbing = BuildCursor(grabbing: true, size);
                _grab = grab;
                _grabbing = grabbing;
                _isCustomLoaded = true;
            }
            catch
            {
                _grab = Cursors.Hand;
                _grabbing = Cursors.Hand;
                _isCustomLoaded = false;
            }
        }
    }

    private static int ResolveNativeCursorSize()
    {
        try
        {
            var cx = GetSystemMetrics(SM_CXCURSOR);
            if (cx is >= 32 and <= 64) return cx;
            if (cx > 64) return 64;
        }
        catch { }
        return 32;
    }

    private static Cursor BuildCursor(bool grabbing, int size)
    {
        var rtb = RenderCursorBitmap(grabbing, size);
        var curBytes = EncodeCurBytes(rtb, hotspotX: size / 2, hotspotY: size / 2);
        using var ms = new MemoryStream(curBytes, writable: false);
        return new Cursor(ms, scaleWithDpi: false);
    }

    private static void DrawGloveC22(DrawingContext dc, bool grabbing)
    {
        var palmGeom = grabbing ? FanFistGeom : FanOpenGeom;
        var seamGeom = grabbing ? FanSeamFistGeom : FanSeamOpenGeom;

        // 轻盈分层纯填充向下投影（无粗阴影描边，保持外轮廓纤细锐利不发脏）
        dc.PushTransform(new TranslateTransform(0.3, 1.5));
        dc.DrawGeometry(ShadowFarBrush, null, palmGeom);
        dc.DrawRoundedRectangle(ShadowFarBrush, null, CuffRect, 1.3, 1.3);
        dc.Pop();

        dc.PushTransform(new TranslateTransform(0.15, 0.95));
        dc.DrawGeometry(ShadowNearBrush, null, palmGeom);
        dc.DrawRoundedRectangle(ShadowNearBrush, null, CuffRect, 1.3, 1.3);
        dc.Pop();

        // 白色手掌 + 1.2px 纤细深炭轮廓 + 0.95px 指缝线
        dc.DrawGeometry(Brushes.White, PalmOutlinePen, palmGeom);
        dc.DrawGeometry(null, FineOutlinePen, seamGeom);

        // 主题蓝腕带（#007AFF）+ 0.95px 轮廓 + 右侧精致白色袖扣圆点
        dc.DrawRoundedRectangle(CuffBrush, FineOutlinePen, CuffRect, 1.3, 1.3);
        dc.DrawEllipse(Brushes.White, null, CuffDotCenter, 0.65, 0.65);
    }

    private static Geometry ParseFrozen(string data)
    {
        var g = Geometry.Parse(data);
        if (g.CanFreeze) g.Freeze();
        return g;
    }

    private static SolidColorBrush FreezeBrush(Color color)
    {
        var b = new SolidColorBrush(color);
        b.Freeze();
        return b;
    }

    private static Pen FreezePen(Brush brush, double thickness)
    {
        var p = new Pen(brush, thickness)
        {
            LineJoin = PenLineJoin.Round,
            StartLineCap = PenLineCap.Round,
            EndLineCap = PenLineCap.Round,
        };
        p.Freeze();
        return p;
    }

    /// <summary>将 Pbgra32 位图编码为标准 Windows 32-bit BGRA `.cur` 二进制流（含中心热点与 1bpp AND 掩码）。</summary>
    private static byte[] EncodeCurBytes(BitmapSource bmp, int hotspotX, int hotspotY)
    {
        int w = bmp.PixelWidth;
        int h = bmp.PixelHeight;
        int stride = w * 4;
        var pixels = new byte[h * stride];
        bmp.CopyPixels(pixels, stride, 0);

        int xorSize = w * h * 4;
        int andStride = ((w + 31) / 32) * 4;
        int andSize = andStride * h;
        int imageSize = 40 + xorSize + andSize;

        using var ms = new MemoryStream(22 + imageSize);
        using var bw = new BinaryWriter(ms);

        // ICONDIR (6 bytes)
        bw.Write((ushort)0); // reserved
        bw.Write((ushort)2); // type = 2 (.cur)
        bw.Write((ushort)1); // count = 1

        // ICONDIRENTRY (16 bytes)
        bw.Write((byte)(w >= 256 ? 0 : w));
        bw.Write((byte)(h >= 256 ? 0 : h));
        bw.Write((byte)0); // colorCount
        bw.Write((byte)0); // reserved
        bw.Write((ushort)Math.Clamp(hotspotX, 0, Math.Max(0, w - 1)));
        bw.Write((ushort)Math.Clamp(hotspotY, 0, Math.Max(0, h - 1)));
        bw.Write((uint)imageSize);
        bw.Write((uint)22); // imageOffset = 6 + 16

        // BITMAPINFOHEADER (40 bytes)
        bw.Write((uint)40);
        bw.Write(w);
        bw.Write(h * 2); // XOR + AND height
        bw.Write((ushort)1);  // biPlanes
        bw.Write((ushort)32); // biBitCount
        bw.Write((uint)0);    // BI_RGB
        bw.Write((uint)(xorSize + andSize));
        bw.Write(0); // biXPelsPerMeter
        bw.Write(0); // biYPelsPerMeter
        bw.Write((uint)0); // biClrUsed
        bw.Write((uint)0); // biClrImportant

        // Bottom-up 32-bit straight-alpha BGRA XOR bitmap
        var rowBuf = new byte[stride];
        for (int y = h - 1; y >= 0; y--)
        {
            int srcRow = y * stride;
            for (int x = 0; x < w; x++)
            {
                int idx = srcRow + x * 4;
                byte b = pixels[idx];
                byte g = pixels[idx + 1];
                byte r = pixels[idx + 2];
                byte a = pixels[idx + 3];

                if (a is > 0 and < 255)
                {
                    b = (byte)Math.Min(255, (b * 255 + (a >> 1)) / a);
                    g = (byte)Math.Min(255, (g * 255 + (a >> 1)) / a);
                    r = (byte)Math.Min(255, (r * 255 + (a >> 1)) / a);
                }

                int dst = x * 4;
                rowBuf[dst] = b;
                rowBuf[dst + 1] = g;
                rowBuf[dst + 2] = r;
                rowBuf[dst + 3] = a;
            }
            bw.Write(rowBuf);
        }

        // Bottom-up 1bpp AND mask (1 = transparent where alpha == 0)
        var maskRow = new byte[andStride];
        for (int y = h - 1; y >= 0; y--)
        {
            Array.Clear(maskRow, 0, andStride);
            int srcRow = y * stride;
            for (int x = 0; x < w; x++)
            {
                if (pixels[srcRow + x * 4 + 3] == 0)
                    maskRow[x >> 3] |= (byte)(0x80 >> (x & 7));
            }
            bw.Write(maskRow);
        }

        bw.Flush();
        return ms.ToArray();
    }

    [DllImport("user32.dll")]
    private static extern int GetSystemMetrics(int nIndex);
}
