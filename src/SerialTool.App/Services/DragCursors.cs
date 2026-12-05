using System.IO;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace SerialTool.App.Services;

/// <summary>
/// 侧栏卡片拖拽专用矢量手套光标对（<see cref="Grab"/> 张开手掌 ✋ 与 <see cref="Grabbing"/> 握紧拳头 ✊）。
/// 按系统原生光标尺寸（SM_CXCURSOR，32~64px）矢量栅格化并编码为 32-bit BGRA .cur 流，
/// 避免高 DPI 缩放模糊；若创建失败则安全回退至 <see cref="Cursors.Hand"/>。
/// </summary>
public static class DragCursors
{
    private const int SM_CXCURSOR = 13;

    private static readonly object SyncLock = new();
    private static bool _initialized;
    private static Cursor _grab = Cursors.Hand;
    private static Cursor _grabbing = Cursors.Hand;
    private static bool _isCustomLoaded;

    /// <summary>悬停可拖拽卡片顶栏时的张开手掌光标（✋）。</summary>
    public static Cursor Grab
    {
        get
        {
            EnsureLoaded();
            return _grab;
        }
    }

    /// <summary>按下并拖动卡片时的握拳抓取光标（✊）。</summary>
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

    /// <summary>将张开手掌（<paramref name="grabbing"/>=false）或握拳（true）手套矢量渲染为透明背景位图（供预览/校验复用）。</summary>
    public static RenderTargetBitmap RenderCursorBitmap(bool grabbing, int size)
    {
        size = Math.Clamp(size, 16, 256);
        var scale = size / 32.0;

        var dv = new DrawingVisual();
        using (var dc = dv.RenderOpen())
        {
            dc.PushTransform(new ScaleTransform(scale, scale));
            DrawGlove(dc, grabbing);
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

    private static void DrawGlove(DrawingContext dc, bool grabbing)
    {
        var outlineGeom = BuildGloveOutline(grabbing);
        var innerLines = BuildGloveInnerLines(grabbing);

        // 柔和双层投影（纯矢量，兼容软件/硬件渲染）
        var shadowFillOuter = new SolidColorBrush(Color.FromArgb(0x20, 0x00, 0x00, 0x00));
        var shadowFillInner = new SolidColorBrush(Color.FromArgb(0x2E, 0x00, 0x00, 0x00));
        var shadowPen = new Pen(new SolidColorBrush(Color.FromArgb(0x1C, 0x00, 0x00, 0x00)), 2.8)
        {
            LineJoin = PenLineJoin.Round,
            StartLineCap = PenLineCap.Round,
            EndLineCap = PenLineCap.Round,
        };
        shadowFillOuter.Freeze();
        shadowFillInner.Freeze();
        shadowPen.Freeze();

        dc.PushTransform(new TranslateTransform(0.9, 1.6));
        dc.DrawGeometry(shadowFillOuter, shadowPen, outlineGeom);
        dc.Pop();

        dc.PushTransform(new TranslateTransform(0.45, 0.9));
        dc.DrawGeometry(shadowFillInner, null, outlineGeom);
        dc.Pop();

        // 纯白填充 + 锐利深炭描边（macOS / Chrome / Figma 经典手套视觉）
        var strokeBrush = new SolidColorBrush(Color.FromRgb(0x1A, 0x1A, 0x1A));
        strokeBrush.Freeze();

        var outerPen = new Pen(strokeBrush, 1.65)
        {
            LineJoin = PenLineJoin.Round,
            StartLineCap = PenLineCap.Round,
            EndLineCap = PenLineCap.Round,
        };
        outerPen.Freeze();

        var innerPen = new Pen(strokeBrush, 1.35)
        {
            LineJoin = PenLineJoin.Round,
            StartLineCap = PenLineCap.Round,
            EndLineCap = PenLineCap.Round,
        };
        innerPen.Freeze();

        dc.DrawGeometry(Brushes.White, outerPen, outlineGeom);
        dc.DrawGeometry(null, innerPen, innerLines);
    }

    private static StreamGeometry BuildGloveOutline(bool grabbing)
    {
        var g = new StreamGeometry();
        using (var ctx = g.Open())
        {
            if (!grabbing)
            {
                // 张开五指手掌（32×32 坐标，重心居中）
                ctx.BeginFigure(new Point(8.4, 19.2), isFilled: true, isClosed: true);

                // 拇指（左上伸出）
                ctx.LineTo(new Point(4.6, 14.3), true, true);
                ctx.QuadraticBezierTo(new Point(3.5, 12.6), new Point(5.0, 11.4), true, true);
                ctx.QuadraticBezierTo(new Point(6.6, 10.4), new Point(8.1, 12.1), true, true);
                ctx.LineTo(new Point(10.0, 14.8), true, true);

                // 食指
                ctx.LineTo(new Point(9.7, 6.2), true, true);
                ctx.QuadraticBezierTo(new Point(9.7, 4.1), new Point(11.35, 4.1), true, true);
                ctx.QuadraticBezierTo(new Point(13.0, 4.1), new Point(13.0, 6.2), true, true);
                ctx.LineTo(new Point(13.1, 12.0), true, true);

                // 中指（最高）
                ctx.LineTo(new Point(13.2, 4.5), true, true);
                ctx.QuadraticBezierTo(new Point(13.2, 2.4), new Point(14.95, 2.4), true, true);
                ctx.QuadraticBezierTo(new Point(16.7, 2.4), new Point(16.7, 4.5), true, true);
                ctx.LineTo(new Point(16.7, 12.0), true, true);

                // 无名指
                ctx.LineTo(new Point(16.9, 5.5), true, true);
                ctx.QuadraticBezierTo(new Point(16.9, 3.5), new Point(18.6, 3.5), true, true);
                ctx.QuadraticBezierTo(new Point(20.3, 3.5), new Point(20.3, 5.5), true, true);
                ctx.LineTo(new Point(20.2, 12.8), true, true);

                // 小指
                ctx.LineTo(new Point(20.7, 8.3), true, true);
                ctx.QuadraticBezierTo(new Point(20.8, 6.5), new Point(22.35, 6.5), true, true);
                ctx.QuadraticBezierTo(new Point(23.9, 6.5), new Point(23.9, 8.4), true, true);

                // 右侧手掌与腕部
                ctx.LineTo(new Point(23.9, 17.6), true, true);
                ctx.QuadraticBezierTo(new Point(23.9, 23.0), new Point(21.2, 26.8), true, true);
                ctx.LineTo(new Point(11.8, 26.8), true, true);
                ctx.QuadraticBezierTo(new Point(10.0, 23.8), new Point(8.4, 19.2), true, true);
            }
            else
            {
                // 握紧拳头（32×32 坐标，紧凑四指弯曲指节 + 内收拇指）
                ctx.BeginFigure(new Point(9.2, 21.8), isFilled: true, isClosed: true);

                // 内收拇指
                ctx.QuadraticBezierTo(new Point(6.6, 18.4), new Point(6.6, 15.6), true, true);
                ctx.QuadraticBezierTo(new Point(6.6, 13.0), new Point(8.8, 13.0), true, true);
                ctx.QuadraticBezierTo(new Point(10.1, 13.0), new Point(10.2, 14.5), true, true);

                // 弯曲食指指节
                ctx.LineTo(new Point(10.2, 11.4), true, true);
                ctx.QuadraticBezierTo(new Point(10.2, 9.2), new Point(11.95, 9.2), true, true);
                ctx.QuadraticBezierTo(new Point(13.7, 9.2), new Point(13.7, 11.4), true, true);
                ctx.LineTo(new Point(13.7, 12.4), true, true);

                // 弯曲中指指节（略高）
                ctx.LineTo(new Point(13.7, 10.6), true, true);
                ctx.QuadraticBezierTo(new Point(13.7, 8.5), new Point(15.5, 8.5), true, true);
                ctx.QuadraticBezierTo(new Point(17.3, 8.5), new Point(17.3, 10.6), true, true);
                ctx.LineTo(new Point(17.3, 12.4), true, true);

                // 弯曲无名指指节
                ctx.LineTo(new Point(17.3, 11.0), true, true);
                ctx.QuadraticBezierTo(new Point(17.3, 9.0), new Point(19.05, 9.0), true, true);
                ctx.QuadraticBezierTo(new Point(20.8, 9.0), new Point(20.8, 11.0), true, true);
                ctx.LineTo(new Point(20.8, 13.0), true, true);

                // 弯曲小指指节
                ctx.LineTo(new Point(20.8, 12.1), true, true);
                ctx.QuadraticBezierTo(new Point(20.8, 10.2), new Point(22.4, 10.2), true, true);
                ctx.QuadraticBezierTo(new Point(24.0, 10.2), new Point(24.0, 12.2), true, true);

                // 拳头右侧与紧凑腕部
                ctx.LineTo(new Point(24.0, 18.0), true, true);
                ctx.QuadraticBezierTo(new Point(23.8, 22.8), new Point(21.2, 25.8), true, true);
                ctx.LineTo(new Point(11.8, 25.8), true, true);
                ctx.QuadraticBezierTo(new Point(10.3, 24.0), new Point(9.2, 21.8), true, true);
            }
        }
        g.Freeze();
        return g;
    }

    private static StreamGeometry BuildGloveInnerLines(bool grabbing)
    {
        var g = new StreamGeometry();
        using (var ctx = g.Open())
        {
            if (!grabbing)
            {
                // 指缝细节短线
                ctx.BeginFigure(new Point(13.1, 11.8), isFilled: false, isClosed: false);
                ctx.LineTo(new Point(13.1, 14.3), true, false);

                ctx.BeginFigure(new Point(16.7, 11.8), isFilled: false, isClosed: false);
                ctx.LineTo(new Point(16.7, 14.3), true, false);

                ctx.BeginFigure(new Point(20.2, 12.6), isFilled: false, isClosed: false);
                ctx.LineTo(new Point(20.1, 14.8), true, false);
            }
            else
            {
                // 拇指内扣折痕 + 弯曲四指指缝线
                ctx.BeginFigure(new Point(10.2, 14.5), isFilled: false, isClosed: false);
                ctx.QuadraticBezierTo(new Point(10.6, 17.0), new Point(12.2, 18.4), true, false);

                ctx.BeginFigure(new Point(13.7, 12.2), isFilled: false, isClosed: false);
                ctx.LineTo(new Point(13.7, 16.4), true, false);

                ctx.BeginFigure(new Point(17.3, 12.2), isFilled: false, isClosed: false);
                ctx.LineTo(new Point(17.3, 16.4), true, false);

                ctx.BeginFigure(new Point(20.8, 12.8), isFilled: false, isClosed: false);
                ctx.LineTo(new Point(20.6, 16.4), true, false);
            }
        }
        g.Freeze();
        return g;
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
