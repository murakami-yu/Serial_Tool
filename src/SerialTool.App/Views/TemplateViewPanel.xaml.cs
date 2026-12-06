using System.ComponentModel;
using System.Globalization;
using System.Text.Json;
using System.Windows;
using System.Windows.Automation.Peers;
using System.Windows.Automation.Provider;
using System.Windows.Controls;
using System.Windows.Documents;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;
using SerialTool.App.Controls;
using SerialTool.App.Services;
using SerialTool.App.ViewModels;
using SerialTool.Core;
using SerialTool.Core.Checksum;
using SerialTool.Core.Framing;

namespace SerialTool.App.Views;

/// <summary>
/// v32 协议工作室内置视图面板（承载于统一主窗「模板」页签）：
/// 左侧模板列表 + 右侧 5 卡工作室（帧结构解剖图 / 边界约定 / 动态段链+载荷子字段 / 校验规则 / 实时报文测试台）。
/// </summary>
public partial class TemplateViewPanel : UserControl, IDisposable
{
    private readonly MainViewModel _vm;
    private readonly List<Border> _fieldRowBorders = new();
    private readonly List<(FrameField Field, TextBlock BadgeTb)> _dataFieldBadges = new();
    private readonly List<TemplateCardView> _templateCards = new();
    private readonly DispatcherTimer _pulseTimer;
    private readonly DispatcherTimer _liveSyncDebounceTimer;
    private readonly DispatcherTimer _benchDebounceTimer;

    private bool _syncingUi;
    private bool _selfNotifyingTemplates;
    private bool _selfSelectingTemplate;
    private bool _hasInitialRender;
    private bool _liveSyncPending;
    private bool _benchPending;
    private string? _pendingSyncStatusOverride;
    private bool _disposed;

    private sealed class TemplateCardView
    {
        public required FrameTemplate Template { get; init; }
        public required TemplateCardBorder Card { get; init; }
        public required CheckBox Switch { get; init; }
        public required TextBlock NameTb { get; init; }
        public required Border FmtPill { get; init; }
        public required TextBlock FmtTb { get; init; }
        public required TextBlock ModeTb { get; init; }
        public required TextBlock SumTb { get; init; }
        public bool IsSelected { get; set; }
        public bool IsHovered { get; set; }
        public bool IsAscii { get; set; }
        public bool SyncingSwitch { get; set; }
    }
    private int _openSubFieldAddIdx = -1;
    private int _editingSubFieldIdx = -1;
    private Border? _pulsingElement;
    private string _pulsingRestoreBrushKey = "BorderBrush";
    private Thickness _pulsingRestoreThickness = new(0.75);

    private sealed record OptionItem(string Value, string Label)
    {
        public override string ToString() => Label;
    }

    private static readonly OptionItem[] SegmentKindOptions =
    {
        new("addr", "地址/控制 (addr)"),
        new("cmd", "命令/功能码 (cmd)"),
        new("length", "长度域 (length)"),
        new("fixed", "保留/固定 (fixed)"),
        new("data", "载荷数据 (data)"),
    };

    private static readonly OptionItem[] LengthScopeOptions =
    {
        new("payload", "仅载荷"),
        new("cmdAndPayload", "命令 + 载荷"),
        new("total", "整帧总长"),
    };

    private static readonly OptionItem[] ChecksumOptions =
    {
        new("none", "无校验 (none)"),
        new("xor", "XOR8 异或"),
        new("sum8", "Sum8 累加和"),
        new("crc8", "CRC-8"),
        new("crc16Modbus", "CRC-16 Modbus"),
        new("crc16Ccitt", "CRC-16 CCITT"),
        new("crc32", "CRC-32 IEEE"),
    };

    private static readonly OptionItem[] ChecksumEndianOptions =
    {
        new("le", "低字节在前 (LE · Modbus)"),
        new("be", "高字节在前 (BE · 网络序)"),
    };

    private static readonly OptionItem[] ChecksumScopeOptions =
    {
        new("all", "含帧头 → 校验前"),
        new("afterHeader", "帧头后 → 校验前"),
        new("payload", "仅载荷 (Payload)"),
    };

    private static readonly string[] SubFieldDataTypes =
    {
        "u8", "i8", "u16", "i16", "u32", "i32", "f32", "ascii",
    };

    public TemplateViewPanel(MainViewModel vm)
    {
        _vm = vm;
        InitializeComponent();

        FormatSeg.ItemsSource = new[] { "二进制 HEX", "ASCII 文本" };
        FramingSeg.ItemsSource = new[] { "长度域", "固定总长", "帧尾定界", "超时分帧" };
        EndianSeg.ItemsSource = new[] { "大端 BE", "小端 LE" };

        ChecksumCombo.ItemsSource = ChecksumOptions;
        ChecksumEndianCombo.ItemsSource = ChecksumEndianOptions;
        ChecksumScopeCombo.ItemsSource = ChecksumScopeOptions;

        _pulseTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(950) };
        _pulseTimer.Tick += (_, _) => ClearPulse();

        _liveSyncDebounceTimer = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromMilliseconds(60),
        };
        _benchDebounceTimer = new DispatcherTimer(DispatcherPriority.Background)
        {
            Interval = TimeSpan.FromMilliseconds(60),
        };

        _liveSyncDebounceTimer.Tick += (_, _) =>
        {
            _liveSyncDebounceTimer.Stop();
            if (_disposed || !_liveSyncPending) return;
            var status = _pendingSyncStatusOverride;
            _liveSyncPending = false;
            _benchPending = false;
            _pendingSyncStatusOverride = null;
            _benchDebounceTimer.Stop();
            NotifyLiveSync(status);
        };

        _benchDebounceTimer.Tick += (_, _) =>
        {
            _benchDebounceTimer.Stop();
            if (_disposed || !_benchPending) return;
            _benchPending = false;
            RenderTestBench();
        };

        if (_vm.SelectedTemplate is null && _vm.Templates.Count > 0)
            SetSelectedTemplateSilently(_vm.Templates[0]);

        _vm.PropertyChanged += OnVmPropertyChanged;
        _vm.TemplatesChanged += OnVmTemplatesChanged;
        Appearance.Instance.PropertyChanged += OnAppearanceChanged;
        Appearance.Instance.BatchCommitted += OnAppearanceBatchCommitted;

        Loaded += (_, _) =>
        {
            if (_disposed || _hasInitialRender) return;
            _hasInitialRender = true;
            RenderAll(resetTestInput: true);
        };
        IsVisibleChanged += OnPanelIsVisibleChanged;
    }

    public void Dispose()
    {
        if (_disposed) return;
        FlushPendingSync();
        _disposed = true;
        _pulseTimer.Stop();
        _liveSyncDebounceTimer.Stop();
        _benchDebounceTimer.Stop();
        IsVisibleChanged -= OnPanelIsVisibleChanged;
        _vm.PropertyChanged -= OnVmPropertyChanged;
        _vm.TemplatesChanged -= OnVmTemplatesChanged;
        Appearance.Instance.PropertyChanged -= OnAppearanceChanged;
        Appearance.Instance.BatchCommitted -= OnAppearanceBatchCommitted;

        // 退出时若所有模板均合法，自动落盘防止未点击保存的实时改动丢失
        if (_vm.Templates.All(IsTemplateValid))
            _vm.SaveTemplates();
    }

    private void OnPanelIsVisibleChanged(object sender, DependencyPropertyChangedEventArgs e)
    {
        if (_disposed) return;
        if (e.NewValue is true)
        {
            if (!IsLoaded) return;
            _hasInitialRender = true;
            // 切回模板页签时同步外部（如调试页仲裁胶囊）所做的启用/切换变更
            if (_vm.SelectedTemplate is null && _vm.Templates.Count > 0)
                SetSelectedTemplateSilently(_vm.Templates[0]);
            RenderAll(resetTestInput: true);
        }
        else if (e.NewValue is false)
        {
            FlushPendingSync();
            // 切离模板页签时校验全部模板：全部合法则持久化并重建解析器；存在错误则显式红字告警，不静默跳过
            if (TryValidateTemplates(out var bad, out var err))
            {
                _vm.SaveTemplates();
                _vm.RebuildParser();
                RaiseTemplatesChangedSafe();
                SetFooterStatus("协议模板修改实时同步", isError: false);
            }
            else
            {
                var warn = $"⚠ 模板「{bad!.Name}」存在错误：{err}，尚未同步至实时解析";
                SetFooterStatus(warn, isError: true);
                _vm.StatusText = warn;
            }
        }
    }

    private static bool IsTemplateValid(FrameTemplate t)
    {
        try { t.Validate(); return true; }
        catch { return false; }
    }

    private bool TryValidateTemplates(out FrameTemplate? invalidTemplate, out string? errorMessage)
    {
        // 优先校验当前正在编辑的模板，让错误定位最直观
        if (Current is { } cur)
        {
            try { cur.Validate(); }
            catch (FormatException ex)
            {
                invalidTemplate = cur;
                errorMessage = ex.Message;
                return false;
            }
        }
        foreach (var t in _vm.Templates)
        {
            if (ReferenceEquals(t, Current)) continue;
            try { t.Validate(); }
            catch (FormatException ex)
            {
                invalidTemplate = t;
                errorMessage = ex.Message;
                return false;
            }
        }
        invalidTemplate = null;
        errorMessage = null;
        return true;
    }

    private bool RefreshFooterSyncStatus(string? normalMessage = null)
    {
        if (!TryValidateTemplates(out var bad, out var err))
        {
            var prefix = string.IsNullOrEmpty(normalMessage) ? string.Empty : $"{normalMessage}；";
            SetFooterStatus($"{prefix}⚠ 模板「{bad!.Name}」存在错误：{err}，尚未同步至实时解析", isError: true);
            return false;
        }
        SetFooterStatus(normalMessage ?? "协议模板修改实时同步", isError: false);
        return true;
    }

    private FrameTemplate? Current => _vm.SelectedTemplate;

    private void SetSelectedTemplateSilently(FrameTemplate? t)
    {
        _selfSelectingTemplate = true;
        try { _vm.SelectedTemplate = t; }
        finally { _selfSelectingTemplate = false; }
    }

    private void SelectTemplateFromPanel(FrameTemplate t)
    {
        if (ReferenceEquals(_vm.SelectedTemplate, t)) return;
        FlushPendingSync();
        SetSelectedTemplateSilently(t);
        RenderAll(resetTestInput: true);
    }

    private void OnVmPropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (_disposed || !IsVisible || _selfSelectingTemplate) return;
        if (e.PropertyName == nameof(MainViewModel.SelectedTemplate))
            Dispatcher.BeginInvoke(() =>
            {
                if (!_disposed && IsVisible)
                    RenderAll(resetTestInput: true);
            });
    }

    private void OnVmTemplatesChanged(object? sender, EventArgs e)
    {
        if (_disposed || _selfNotifyingTemplates || !IsVisible) return;
        Dispatcher.BeginInvoke(() =>
        {
            if (!_disposed && IsVisible)
                RenderAll(resetTestInput: false);
        });
    }

    private void OnAppearanceChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (_disposed || Appearance.Instance.IsBatchUpdating) return;
        DispatchThemeVisualsRefresh();
    }

    private void OnAppearanceBatchCommitted()
    {
        if (_disposed) return;
        DispatchThemeVisualsRefresh();
    }

    private void DispatchThemeVisualsRefresh()
    {
        void RefreshThemeVisuals()
        {
            if (_disposed) return;
            SyncTemplateList(silentSwitchSync: true, refreshBrushes: true);
            RenderStructureDiagram();
            RenderTestBench();
        }

        if (Dispatcher.CheckAccess())
            RefreshThemeVisuals();
        else
            Dispatcher.BeginInvoke(RefreshThemeVisuals, DispatcherPriority.Loaded);
    }

    private bool _isNarrowStudio;
    private bool _isCompactBoundary;

    private void TemplatePanel_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (!e.WidthChanged || ActualWidth <= 1.0)
            return;

        var wantNarrow = _isNarrowStudio ? ActualWidth < 888.0 : ActualWidth < 880.0;
        if (wantNarrow != _isNarrowStudio)
        {
            _isNarrowStudio = wantNarrow;
            var listW = wantNarrow ? 196.0 : 248.0;
            TemplateListColDef.Width = new GridLength(listW);

            var kindColW = wantNarrow ? 142.0 : 166.0;
            ChainKindHeaderCol.Width = new GridLength(kindColW);
            foreach (var rowBd in _fieldRowBorders)
            {
                if (rowBd.Child is Grid rowGrid && rowGrid.ColumnDefinitions.Count >= 2)
                    rowGrid.ColumnDefinitions[1].Width = new GridLength(kindColW);
            }
        }
    }

    private void SecBoundary_SizeChanged(object sender, SizeChangedEventArgs e)
    {
        if (!e.WidthChanged || SecBoundary.ActualWidth <= 1.0)
            return;

        // 20 DIP 迟滞带（<620 切紧凑 4 行，>=640 切回宽屏 2 行），消除纵向滚动条显隐 17px 引发的往返振荡
        var wantCompact = _isCompactBoundary ? SecBoundary.ActualWidth < 640.0 : SecBoundary.ActualWidth < 620.0;
        if (wantCompact != _isCompactBoundary)
            ApplySecBoundaryLayout(wantCompact);
    }

    private void ApplySecBoundaryLayout(bool compact)
    {
        _isCompactBoundary = compact;
        DetachFromParentPanel(BoundaryNameGroup);
        DetachFromParentPanel(BoundaryFormatGroup);
        DetachFromParentPanel(BoundaryFramingGroup);
        DetachFromParentPanel(BoundaryHeaderGroup);
        DetachFromParentPanel(BoundaryBound2Group);
        DetachFromParentPanel(BoundaryEndianGroup);
        DetachFromParentPanel(BoundaryMaxLenGroup);

        if (compact)
        {
            Grid.SetColumn(BoundaryNameGroup, 0);
            BoundaryCompactRow1.Children.Add(BoundaryNameGroup);
            Grid.SetColumn(BoundaryFormatGroup, 2);
            BoundaryCompactRow1.Children.Add(BoundaryFormatGroup);

            Grid.SetColumn(BoundaryFramingGroup, 0);
            BoundaryCompactRow2.Children.Add(BoundaryFramingGroup);

            Grid.SetColumn(BoundaryHeaderGroup, 0);
            BoundaryCompactRow3.Children.Add(BoundaryHeaderGroup);
            Grid.SetColumn(BoundaryBound2Group, 2);
            BoundaryCompactRow3.Children.Add(BoundaryBound2Group);

            Grid.SetColumn(BoundaryEndianGroup, 0);
            BoundaryCompactRow4.Children.Add(BoundaryEndianGroup);
            Grid.SetColumn(BoundaryMaxLenGroup, 2);
            BoundaryCompactRow4.Children.Add(BoundaryMaxLenGroup);

            BoundaryWideHost.Visibility = Visibility.Collapsed;
            BoundaryCompactHost.Visibility = Visibility.Visible;
        }
        else
        {
            Grid.SetColumn(BoundaryNameGroup, 0);
            BoundaryWideRow1.Children.Add(BoundaryNameGroup);
            Grid.SetColumn(BoundaryFormatGroup, 2);
            BoundaryWideRow1.Children.Add(BoundaryFormatGroup);
            Grid.SetColumn(BoundaryFramingGroup, 4);
            BoundaryWideRow1.Children.Add(BoundaryFramingGroup);

            Grid.SetColumn(BoundaryHeaderGroup, 0);
            BoundaryWideRow2.Children.Add(BoundaryHeaderGroup);
            Grid.SetColumn(BoundaryBound2Group, 2);
            BoundaryWideRow2.Children.Add(BoundaryBound2Group);
            Grid.SetColumn(BoundaryEndianGroup, 4);
            BoundaryWideRow2.Children.Add(BoundaryEndianGroup);
            Grid.SetColumn(BoundaryMaxLenGroup, 6);
            BoundaryWideRow2.Children.Add(BoundaryMaxLenGroup);

            BoundaryCompactHost.Visibility = Visibility.Collapsed;
            BoundaryWideHost.Visibility = Visibility.Visible;
        }

        Dispatcher.BeginInvoke(() =>
        {
            if (_disposed) return;
            FormatSeg.SetSelectedIndexImmediate(FormatSeg.SelectedIndex);
            FramingSeg.SetSelectedIndexImmediate(FramingSeg.SelectedIndex);
            EndianSeg.SetSelectedIndexImmediate(EndianSeg.SelectedIndex);
        }, DispatcherPriority.Loaded);
    }

    private static void DetachFromParentPanel(UIElement el)
    {
        if (VisualTreeHelper.GetParent(el) is Panel p)
            p.Children.Remove(el);
    }

    private void RaiseTemplatesChangedSafe()
    {
        _selfNotifyingTemplates = true;
        try { _vm.NotifyTemplatesChanged(); }
        finally { _selfNotifyingTemplates = false; }
    }

    // ---------- 整页刷新协调 ----------

    private void RenderAll(bool resetTestInput)
    {
        CancelPendingSync();
        _openSubFieldAddIdx = -1;
        _editingSubFieldIdx = -1;
        SyncTemplateList(silentSwitchSync: true);
        var t = Current;
        if (t is null)
        {
            StructStrip.Children.Clear();
            FieldsHost.Children.Clear();
            _fieldRowBorders.Clear();
            _dataFieldBadges.Clear();
            BenchSegsHost.Children.Clear();
            BenchValsHost.Children.Clear();
            return;
        }

        _syncingUi = true;
        try
        {
            ToggleSwitchBehavior.SetCheckedImmediate(EnableSwitch, t.Enabled);
            NameInput.Text = t.Name;

            bool isAscii = string.Equals(t.Format, "ascii", StringComparison.OrdinalIgnoreCase);
            FormatSeg.SetSelectedIndexImmediate(isAscii ? 1 : 0);

            FramingSeg.SetSelectedIndexImmediate(t.FramingMode switch
            {
                "fixed" => 1,
                "footer" => 2,
                "timeout" => 3,
                _ => 0,
            });

            EndianSeg.SetSelectedIndexImmediate(t.DefaultBigEndian ? 0 : 1);

            HeaderLabel.Text = isAscii ? "帧头 Sync (HEX / 如 24=$)" : "帧头 Sync (HEX)";
            HeaderInput.Text = t.Header;
            UpdateBound2Field(t);
            MaxLenInput.Text = t.MaxFrameLength.ToString(CultureInfo.InvariantCulture);

            SelectOption(ChecksumCombo, t.Checksum, "none");
            SelectOption(ChecksumEndianCombo, t.ChecksumBigEndian ? "be" : "le", "be");
            SelectOption(ChecksumScopeCombo, NormalizeScope(t.ChecksumScope), "all");
            UpdateChecksumControlStates(t);

            if (string.IsNullOrWhiteSpace(t.SampleHex))
                t.SampleHex = SafeBuildSampleHex(t);
            if (resetTestInput)
                TestInput.Text = t.SampleHex;
        }
        finally
        {
            _syncingUi = false;
        }

        RenderFields();
        RenderStructureDiagram();
        RenderTestBench();
        RefreshFooterSyncStatus();
    }

    private void UpdateBound2Field(FrameTemplate t)
    {
        if (t.FramingMode == "timeout")
        {
            HexEditBehavior.SetIsEnabled(Bound2Input, false);
            Bound2Label.Text = "分帧超时 (ms)";
            Bound2Input.Text = t.TimeoutMs.ToString(CultureInfo.InvariantCulture);
            UiProps.SetPlaceholder(Bound2Input, "20");
        }
        else
        {
            bool req = t.FramingMode == "footer";
            Bound2Label.Text = req ? "帧尾 Tail (必填 · HEX)" : "帧尾 Tail (可选 · HEX)";
            Bound2Input.Text = t.Footer;
            UiProps.SetPlaceholder(Bound2Input, req ? "如 0D 0A 或 ED" : "可留空");
            HexEditBehavior.SetIsEnabled(Bound2Input, true);
        }
    }

    private void UpdateChecksumControlStates(FrameTemplate t)
    {
        int ckSize = Checksums.SizeOf(t.ChecksumAlg);
        ChecksumEndianCombo.IsEnabled = ckSize > 1;
        ChecksumScopeCombo.IsEnabled = ckSize > 0;
    }

    private void CancelPendingSync()
    {
        _liveSyncDebounceTimer.Stop();
        _benchDebounceTimer.Stop();
        _liveSyncPending = false;
        _benchPending = false;
        _pendingSyncStatusOverride = null;
    }

    private void ScheduleLiveSync(string? statusOverride = null)
    {
        if (_disposed) return;
        if (statusOverride is not null)
            _pendingSyncStatusOverride = statusOverride;
        _liveSyncPending = true;
        _liveSyncDebounceTimer.Stop();
        _liveSyncDebounceTimer.Start();
    }

    private void ScheduleTestBenchRender()
    {
        if (_disposed || _liveSyncPending) return;
        _benchPending = true;
        _benchDebounceTimer.Stop();
        _benchDebounceTimer.Start();
    }

    private void FlushPendingSync()
    {
        _liveSyncDebounceTimer.Stop();
        _benchDebounceTimer.Stop();
        if (_disposed)
        {
            _liveSyncPending = false;
            _benchPending = false;
            _pendingSyncStatusOverride = null;
            return;
        }
        if (_liveSyncPending)
        {
            var status = _pendingSyncStatusOverride;
            _liveSyncPending = false;
            _benchPending = false;
            _pendingSyncStatusOverride = null;
            NotifyLiveSync(status);
        }
        else if (_benchPending)
        {
            _benchPending = false;
            RenderTestBench();
        }
    }

    private void NotifyLiveSync(string? statusOverride = null)
    {
        CancelPendingSync();
        SyncTemplateList(silentSwitchSync: true);
        RenderStructureDiagram();
        RenderTestBench();
        RaiseTemplatesChangedSafe();
        RefreshFooterSyncStatus(statusOverride);
    }

    private void SetFooterStatus(string text, bool isError)
    {
        FooterStatusText.Text = text;
        FooterStatusText.ToolTip = text;
        FooterStatusText.FontWeight = isError ? FontWeights.Medium : FontWeights.Normal;
        FooterStatusText.SetResourceReference(TextBlock.ForegroundProperty, isError ? "DangerBrush" : "MutedBrush");
    }

    // ---------- 左侧：协议模板列表（原位复用，切换零重建、开关与文本零弹动） ----------

    private void SyncTemplateList(bool silentSwitchSync, bool refreshBrushes = false)
    {
        var cur = Current;

        // 1) 移除已不存在的模板卡片
        for (int i = _templateCards.Count - 1; i >= 0; i--)
        {
            if (!_vm.Templates.Contains(_templateCards[i].Template))
            {
                TemplateListHost.Children.Remove(_templateCards[i].Card);
                _templateCards.RemoveAt(i);
            }
        }

        // 2) 按当前模板顺序原位复用或增量创建卡片
        for (int i = 0; i < _vm.Templates.Count; i++)
        {
            var t = _vm.Templates[i];
            int existingIdx = _templateCards.FindIndex(c => ReferenceEquals(c.Template, t));
            TemplateCardView cv;
            bool isNew = existingIdx < 0;

            if (isNew)
            {
                cv = CreateTemplateCard(t);
                _templateCards.Insert(i, cv);
                TemplateListHost.Children.Insert(i, cv.Card);
            }
            else
            {
                cv = _templateCards[existingIdx];
                if (existingIdx != i)
                {
                    _templateCards.RemoveAt(existingIdx);
                    _templateCards.Insert(i, cv);
                    TemplateListHost.Children.Remove(cv.Card);
                    TemplateListHost.Children.Insert(i, cv.Card);
                }
            }

            UpdateTemplateCard(cv, selected: ReferenceEquals(t, cur), silentSwitchSync: silentSwitchSync || isNew, forceVisuals: isNew || refreshBrushes);
        }
    }

    private TemplateCardView CreateTemplateCard(FrameTemplate t)
    {
        var card = new TemplateCardBorder(
            () => string.IsNullOrWhiteSpace(t.Name) ? "未命名协议" : t.Name,
            () => SelectTemplateFromPanel(t))
        {
            CornerRadius = new CornerRadius(10),
            Padding = new Thickness(8, 7, 8, 7),
            Margin = new Thickness(0, 0, 0, 5),
            BorderThickness = new Thickness(1),
            Background = Brushes.Transparent,
            BorderBrush = Brushes.Transparent,
            Cursor = Cursors.Hand,
            Focusable = true,
            SnapsToDevicePixels = true,
        };
        card.SetResourceReference(FrameworkElement.FocusVisualStyleProperty, "SoftFocusVisual");

        var row = new Grid();
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(8) });
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });

        var sw = new CheckBox
        {
            Style = (Style)FindResource("ToggleSwitchXsStyle"),
            IsChecked = t.Enabled,
            VerticalAlignment = VerticalAlignment.Center,
            ToolTip = t.Enabled ? "停用并行仲裁" : "启用并行仲裁",
        };
        Grid.SetColumn(sw, 0);
        row.Children.Add(sw);

        var body = new StackPanel();
        Grid.SetColumn(body, 2);

        var topGrid = new Grid { MinHeight = 18 };
        topGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        topGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

        var nameTb = new TextBlock
        {
            FontWeight = FontWeights.Medium,
            FontSize = 12.5,
            TextTrimming = TextTrimming.CharacterEllipsis,
            VerticalAlignment = VerticalAlignment.Center,
        };
        Grid.SetColumn(nameTb, 0);
        topGrid.Children.Add(nameTb);

        var fmtPill = new Border
        {
            CornerRadius = new CornerRadius(5),
            Padding = new Thickness(5, 1, 5, 1),
            Margin = new Thickness(5, 0, 0, 0),
            VerticalAlignment = VerticalAlignment.Center,
        };
        var fmtTb = new TextBlock
        {
            FontSize = 9.5,
            FontWeight = FontWeights.Bold,
        };
        fmtPill.Child = fmtTb;
        Grid.SetColumn(fmtPill, 1);
        topGrid.Children.Add(fmtPill);

        body.Children.Add(topGrid);

        var metaGrid = new Grid { Margin = new Thickness(0, 3, 0, 0) };
        metaGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        metaGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });

        var modePill = new Border
        {
            CornerRadius = new CornerRadius(4),
            Padding = new Thickness(5, 1, 5, 1),
            Margin = new Thickness(0, 0, 5, 0),
            VerticalAlignment = VerticalAlignment.Center,
        };
        modePill.SetResourceReference(Border.BackgroundProperty, "FillBrush");
        var modeTb = new TextBlock { FontSize = 10 };
        modeTb.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");
        modePill.Child = modeTb;
        Grid.SetColumn(modePill, 0);
        metaGrid.Children.Add(modePill);

        var sumTb = new TextBlock
        {
            FontSize = 10.5,
            TextTrimming = TextTrimming.CharacterEllipsis,
            VerticalAlignment = VerticalAlignment.Center,
        };
        sumTb.SetResourceReference(TextBlock.FontFamilyProperty, "MonoFont");
        sumTb.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");
        Grid.SetColumn(sumTb, 1);
        metaGrid.Children.Add(sumTb);

        body.Children.Add(metaGrid);
        row.Children.Add(body);
        card.Child = row;

        var cv = new TemplateCardView
        {
            Template = t,
            Card = card,
            Switch = sw,
            NameTb = nameTb,
            FmtPill = fmtPill,
            FmtTb = fmtTb,
            ModeTb = modeTb,
            SumTb = sumTb,
        };

        void OnSwitchToggled(object? _, RoutedEventArgs args)
        {
            args.Handled = true;
            if (_syncingUi || cv.SyncingSwitch) return;
            t.Enabled = sw.IsChecked == true;
            sw.ToolTip = t.Enabled ? "停用并行仲裁" : "启用并行仲裁";
            if (ReferenceEquals(t, Current))
            {
                _syncingUi = true;
                try { EnableSwitch.IsChecked = t.Enabled; }
                finally { _syncingUi = false; }
            }
            _vm.SaveTemplates();
            _vm.RebuildParser();
            RaiseTemplatesChangedSafe();
            SetFooterStatus($"模板「{t.Name}」已{(t.Enabled ? "启用" : "停用")}并行仲裁", isError: false);
        }
        sw.Checked += OnSwitchToggled;
        sw.Unchecked += OnSwitchToggled;

        card.MouseEnter += (_, _) =>
        {
            cv.IsHovered = true;
            ApplyCardSelectionVisuals(cv, cv.IsSelected, force: true);
        };
        card.MouseLeave += (_, _) =>
        {
            cv.IsHovered = false;
            ApplyCardSelectionVisuals(cv, cv.IsSelected, force: true);
        };
        card.MouseLeftButtonDown += (_, args) =>
        {
            if (args.OriginalSource is DependencyObject dep)
            {
                for (var node = dep; node is not null && !ReferenceEquals(node, card); node = VisualTreeHelper.GetParent(node))
                {
                    if (ReferenceEquals(node, sw)) return;
                }
            }
            args.Handled = true;
            card.Focus();
            SelectTemplateFromPanel(t);
        };
        card.KeyDown += (_, args) =>
        {
            if (_templateCards.Count == 0) return;
            int idx = _templateCards.IndexOf(cv);
            if (idx < 0) return;

            int nextIdx = args.Key switch
            {
                Key.Up => Math.Max(0, idx - 1),
                Key.Down => Math.Min(_templateCards.Count - 1, idx + 1),
                Key.Home => 0,
                Key.End => _templateCards.Count - 1,
                _ => -1,
            };
            if (nextIdx >= 0)
            {
                args.Handled = true;
                var target = _templateCards[nextIdx];
                target.Card.Focus();
                target.Card.BringIntoView();
                SelectTemplateFromPanel(target.Template);
                return;
            }
            if (args.Key is Key.Enter or Key.Space && ReferenceEquals(args.OriginalSource, card))
            {
                args.Handled = true;
                SelectTemplateFromPanel(t);
            }
        };

        return cv;
    }

    private static void UpdateTemplateCard(TemplateCardView cv, bool selected, bool silentSwitchSync, bool forceVisuals)
    {
        var t = cv.Template;

        if ((cv.Switch.IsChecked == true) != t.Enabled)
        {
            cv.SyncingSwitch = true;
            try
            {
                if (silentSwitchSync)
                    ToggleSwitchBehavior.SetCheckedImmediate(cv.Switch, t.Enabled);
                else
                    cv.Switch.IsChecked = t.Enabled;
            }
            finally
            {
                cv.SyncingSwitch = false;
            }
        }

        string tip = t.Enabled ? "停用并行仲裁" : "启用并行仲裁";
        if (!Equals(cv.Switch.ToolTip, tip))
            cv.Switch.ToolTip = tip;

        string name = string.IsNullOrWhiteSpace(t.Name) ? "未命名协议" : t.Name;
        if (cv.NameTb.Text != name)
            cv.NameTb.Text = name;

        bool isAscii = string.Equals(t.Format, "ascii", StringComparison.OrdinalIgnoreCase);
        if (forceVisuals || cv.IsAscii != isAscii)
        {
            cv.IsAscii = isAscii;
            cv.FmtPill.SetResourceReference(Border.BackgroundProperty, isAscii ? "OkBgBrush" : "TintBgBrush");
            cv.FmtTb.Text = isAscii ? "ASCII" : "BIN";
            cv.FmtTb.SetResourceReference(TextBlock.ForegroundProperty, isAscii ? "OkTextBrush" : "TintTextBrush");
        }

        string modeText = FormatModeShort(t);
        if (cv.ModeTb.Text != modeText)
            cv.ModeTb.Text = modeText;

        string sumText = $"{(string.IsNullOrWhiteSpace(t.Header) ? "无帧头" : t.Header.Trim())} · {ChecksumShort(t.Checksum)}";
        if (cv.SumTb.Text != sumText)
            cv.SumTb.Text = sumText;

        ApplyCardSelectionVisuals(cv, selected, force: forceVisuals);
    }

    private static void ApplyCardSelectionVisuals(TemplateCardView cv, bool selected, bool force)
    {
        if (!force && cv.IsSelected == selected) return;
        cv.IsSelected = selected;

        if (selected)
        {
            cv.Card.SetResourceReference(Border.BackgroundProperty, "TintBgBrush");
            cv.Card.SetResourceReference(Border.BorderBrushProperty, "AccentBrush");
            cv.NameTb.SetResourceReference(TextBlock.ForegroundProperty, "TintTextBrush");
        }
        else
        {
            if (cv.IsHovered)
                cv.Card.SetResourceReference(Border.BackgroundProperty, "FillBrush");
            else
                cv.Card.Background = Brushes.Transparent;
            cv.Card.BorderBrush = Brushes.Transparent;
            cv.NameTb.SetResourceReference(TextBlock.ForegroundProperty, "TextBrush");
        }
    }

    // ---------- 卡片 1：交互式帧结构解剖图 ----------

    private void RenderStructureDiagram()
    {
        StructStrip.Children.Clear();
        var t = Current;
        if (t is null) return;

        int off = 0;
        bool varLen = false;
        string NextOffset(int sz)
        {
            if (varLen) return $"变长 · {sz}B";
            var s = sz == 1 ? $"B{off}" : $"B{off}..{off + sz - 1}";
            off += sz;
            return s;
        }

        var hb = Hex.TryParse(t.Header, out var hBytes) ? hBytes : Array.Empty<byte>();
        if (hb.Length > 0)
        {
            StructStrip.Children.Add(BuildDiagramBlock(
                "head", NextOffset(hb.Length), "帧头 Sync", $"{hb.Length}B · {Hex.Encode(hb)}",
                onClick: () => PulseElement(SecBoundary, isSection: true)));
        }

        var hasLen = t.Fields.Any(x => x.Kind == "length");
        for (int i = 0; i < t.Fields.Count; i++)
        {
            int rowIdx = i;
            var f = t.Fields[i];
            if (f.Kind == "data")
            {
                bool isFixed = !hasLen && !f.ScanToFooter && t.FramingMode is not ("footer" or "timeout");
                string offLbl = isFixed && !varLen && f.DataFixedSize >= 0
                    ? (f.DataFixedSize == 0 ? "0B" : NextOffset(f.DataFixedSize))
                    : (varLen = true, $"B{off}..N").Item2;
                string spec = t.FramingMode == "timeout"
                    ? $"超时 {t.TimeoutMs}ms"
                    : f.ScanToFooter || t.FramingMode == "footer"
                        ? "扫描至帧尾"
                        : isFixed
                            ? $"定长 {f.DataFixedSize}B"
                            : "由长度域定界";
                string title = string.IsNullOrWhiteSpace(f.Label) ? "载荷 Payload" : f.Label;
                StructStrip.Children.Add(BuildDiagramBlock(
                    "data", offLbl, title, spec, minWidth: 132,
                    onClick: () => PulseFieldRow(rowIdx)));
            }
            else
            {
                int sz = Math.Clamp(f.Size, 1, 4);
                string extra = f.Kind == "length"
                    ? $" · {(f.BigEndian ? "BE" : "LE")}"
                    : (!string.IsNullOrWhiteSpace(f.MatchHex) ? $" · {f.MatchHex.Trim()}" : "");
                string title = string.IsNullOrWhiteSpace(f.Label) ? FieldKindTitle(f.Kind) : f.Label;
                StructStrip.Children.Add(BuildDiagramBlock(
                    f.Kind, NextOffset(sz), title, $"{sz}B{extra}",
                    onClick: () => PulseFieldRow(rowIdx)));
            }
        }

        int ckSize = Checksums.SizeOf(t.ChecksumAlg);
        if (ckSize > 0)
        {
            string ckOff = varLen ? $"尾-{ckSize}B" : NextOffset(ckSize);
            string ckSpec = ckSize > 1 ? $"{ckSize}B · {(t.ChecksumBigEndian ? "BE" : "LE")}" : $"{ckSize}B";
            StructStrip.Children.Add(BuildDiagramBlock(
                "checksum", ckOff, ChecksumShort(t.Checksum), ckSpec,
                onClick: () => PulseElement(SecChecksum, isSection: true)));
        }

        var fb = Hex.TryParse(t.Footer, out var fBytes) ? fBytes : Array.Empty<byte>();
        if (fb.Length > 0)
        {
            string fOff = varLen ? $"尾{fb.Length}B" : NextOffset(fb.Length);
            StructStrip.Children.Add(BuildDiagramBlock(
                "tail", fOff, "帧尾 Tail", $"{fb.Length}B · {Hex.Encode(fb)}",
                onClick: () => PulseElement(SecBoundary, isSection: true)));
        }

        var sample = SafeBuildSampleHex(t);
        var sampleBytes = Hex.TryParse(sample, out var sb) ? sb.Length : 0;
        TotalSpanText.Text = t.FramingMode == "fixed" && !varLen
            ? $"定长 {sampleBytes} B · 上限 {t.MaxFrameLength} B"
            : $"示例 {sampleBytes} B · 上限 {t.MaxFrameLength} B";
        ExampleHexText.Text = string.IsNullOrEmpty(sample) ? "（请完善帧头或字段配置）" : sample;
    }

    private Border BuildDiagramBlock(
        string kind, string offsetText, string titleText, string specText,
        Action onClick, double minWidth = 84)
    {
        var (fgBrush, bgBrush, bdBrush) = ResolveBlockBrushes(kind, isError: false, isOk: false);

        var sp = new StackPanel { HorizontalAlignment = HorizontalAlignment.Center };

        var offTb = new TextBlock
        {
            Text = offsetText,
            FontSize = 10,
            Opacity = 0.92,
            Foreground = fgBrush,
            HorizontalAlignment = HorizontalAlignment.Center,
        };
        offTb.SetResourceReference(TextBlock.FontFamilyProperty, "MonoFont");
        sp.Children.Add(offTb);

        var titleTb = new TextBlock
        {
            Text = titleText,
            FontSize = 12,
            FontWeight = FontWeights.SemiBold,
            Margin = new Thickness(0, 1, 0, 1),
            Foreground = fgBrush,
            HorizontalAlignment = HorizontalAlignment.Center,
        };
        sp.Children.Add(titleTb);

        var specTb = new TextBlock
        {
            Text = specText,
            FontSize = 10.5,
            Opacity = 0.94,
            Foreground = fgBrush,
            HorizontalAlignment = HorizontalAlignment.Center,
        };
        specTb.SetResourceReference(TextBlock.FontFamilyProperty, "MonoFont");
        sp.Children.Add(specTb);

        var blk = new Border
        {
            CornerRadius = new CornerRadius(10),
            Padding = new Thickness(10, 7, 10, 7),
            Margin = new Thickness(0, 0, 6, 0),
            MinWidth = minWidth,
            Background = bgBrush,
            BorderBrush = bdBrush,
            BorderThickness = new Thickness(1),
            Cursor = Cursors.Hand,
            ToolTip = "点击定位对应配置项",
            Child = sp,
            SnapsToDevicePixels = true,
        };

        blk.MouseEnter += (_, _) => blk.Opacity = 0.88;
        blk.MouseLeave += (_, _) => blk.Opacity = 1.0;
        blk.MouseLeftButtonDown += (_, args) =>
        {
            args.Handled = true;
            onClick();
        };
        return blk;
    }

    private void PulseFieldRow(int rowIdx)
    {
        if (rowIdx >= 0 && rowIdx < _fieldRowBorders.Count)
            PulseElement(_fieldRowBorders[rowIdx], isSection: false);
        else
            PulseElement(SecChain, isSection: true);
    }

    private void PulseElement(Border el, bool isSection)
    {
        ClearPulse();
        el.BringIntoView();

        _pulsingElement = el;
        _pulsingRestoreBrushKey = isSection ? "BorderBrush" : "SeparatorBrush";
        _pulsingRestoreThickness = isSection ? new Thickness(0.75) : new Thickness(0, 0, 0, 1);

        el.SetResourceReference(Border.BorderBrushProperty, "AccentBrush");
        el.BorderThickness = new Thickness(1.6);
        if (!isSection)
            el.SetResourceReference(Border.BackgroundProperty, "TintBgBrush");

        _pulseTimer.Stop();
        _pulseTimer.Start();
    }

    private void ClearPulse()
    {
        _pulseTimer.Stop();
        if (_pulsingElement is null) return;
        _pulsingElement.SetResourceReference(Border.BorderBrushProperty, _pulsingRestoreBrushKey);
        _pulsingElement.BorderThickness = _pulsingRestoreThickness;
        if (_pulsingRestoreBrushKey == "SeparatorBrush")
            _pulsingElement.Background = Brushes.Transparent;
        _pulsingElement = null;
    }

    // ---------- 卡片 3：帧结构段链（零冗余禁用横杠列） ----------

    private void RenderFields()
    {
        FieldsHost.Children.Clear();
        _fieldRowBorders.Clear();
        _dataFieldBadges.Clear();
        var t = Current;
        if (t is null) return;

        for (int i = 0; i < t.Fields.Count; i++)
        {
            int idx = i;
            var f = t.Fields[i];

            var rowBorder = new Border
            {
                Padding = new Thickness(6, 7, 6, 7),
                Background = Brushes.Transparent,
                BorderThickness = new Thickness(0, 0, 0, i < t.Fields.Count - 1 ? 1 : 0),
                SnapsToDevicePixels = true,
            };
            rowBorder.SetResourceReference(Border.BorderBrushProperty, "SeparatorBrush");

            var grid = new Grid();
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(52) });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(_isNarrowStudio ? 142 : 166) });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(36) });

            var mvPanel = new StackPanel
            {
                Orientation = Orientation.Horizontal,
                HorizontalAlignment = HorizontalAlignment.Center,
                VerticalAlignment = VerticalAlignment.Center,
            };
            var upBtn = MakeMiniIconButton("IcoChevronUp", "上移", i > 0, () => MoveField(idx, -1));
            var dnBtn = MakeMiniIconButton("IcoChevronDown", "下移", i < t.Fields.Count - 1, () => MoveField(idx, 1));
            mvPanel.Children.Add(upBtn);
            mvPanel.Children.Add(dnBtn);
            Grid.SetColumn(mvPanel, 0);
            grid.Children.Add(mvPanel);

            var kindBox = new ComboBox
            {
                ItemsSource = SegmentKindOptions,
                Height = 28,
                MinWidth = 0,
                Margin = new Thickness(4, 0, 6, 0),
                VerticalAlignment = VerticalAlignment.Center,
            };
            SelectOption(kindBox, f.Kind, "fixed");
            kindBox.SelectionChanged += (_, _) =>
            {
                if (kindBox.SelectedItem is not OptionItem opt || opt.Value == f.Kind) return;
                f.Kind = opt.Value;
                if (f.Kind != "data" && f.Size <= 0) f.Size = 1;
                if (f.Kind == "length") f.BigEndian = t.DefaultBigEndian;
                if (f.Kind == "data") f.ScanToFooter = t.FramingMode == "footer";
                _openSubFieldAddIdx = -1;
                _editingSubFieldIdx = -1;
                RenderFields();
                NotifyLiveSync();
            };
            Grid.SetColumn(kindBox, 1);
            grid.Children.Add(kindBox);

            var paramsEl = BuildDynamicFieldParams(t, f, idx);
            Grid.SetColumn(paramsEl, 2);
            grid.Children.Add(paramsEl);

            var delBtn = new Button
            {
                Style = (Style)FindResource("BorderlessIconButton"),
                Width = 26,
                Height = 26,
                ToolTip = "删除该段",
                HorizontalAlignment = HorizontalAlignment.Center,
                VerticalAlignment = VerticalAlignment.Center,
            };
            UiProps.SetIconData(delBtn, TryFindResource("IcoTrash") as Geometry);
            UiProps.SetIconSize(delBtn, 13.5);
            delBtn.Click += (_, _) =>
            {
                if (t.Fields.Count <= 1)
                {
                    SetFooterStatus("字段链至少保留 1 个段", isError: true);
                    return;
                }
                t.Fields.RemoveAt(idx);
                _openSubFieldAddIdx = -1;
                _editingSubFieldIdx = -1;
                RenderFields();
                NotifyLiveSync();
            };
            Grid.SetColumn(delBtn, 3);
            grid.Children.Add(delBtn);

            rowBorder.Child = grid;
            _fieldRowBorders.Add(rowBorder);
            FieldsHost.Children.Add(rowBorder);
        }
    }

    private FrameworkElement BuildDynamicFieldParams(FrameTemplate t, FrameField f, int idx)
    {
        if (f.Kind is "addr" or "fixed")
        {
            var wrap = new WrapPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(4, 0, 4, 0) };

            wrap.Children.Add(MakeInlineLabeledInput("字节数", f.Size.ToString(CultureInfo.InvariantCulture), 46, "B", true, txt =>
            {
                if (int.TryParse(txt.Trim(), out var v) && v is >= 1 and <= 4)
                {
                    f.Size = v;
                    ScheduleLiveSync();
                }
            }));

            wrap.Children.Add(MakeInlineLabeledInput("固定匹配 HEX", f.MatchHex, 88, null, true, txt =>
            {
                f.MatchHex = txt.Trim();
                ScheduleLiveSync();
            }, placeholder: "任意", hexMode: true));

            wrap.Children.Add(MakeInlineLabeledInput("标签", f.Label, 86, null, false, txt =>
            {
                f.Label = txt.Trim();
                ScheduleLiveSync();
            }, placeholder: "可选"));

            return wrap;
        }

        if (f.Kind == "cmd")
        {
            var wrap = new WrapPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(4, 0, 4, 0) };

            wrap.Children.Add(MakeInlineLabeledInput("字节数", f.Size.ToString(CultureInfo.InvariantCulture), 46, "B", true, txt =>
            {
                if (int.TryParse(txt.Trim(), out var v) && v is >= 1 and <= 4)
                {
                    f.Size = v;
                    ScheduleLiveSync();
                }
            }));

            wrap.Children.Add(MakeInlineLabeledInput("匹配 HEX", f.MatchHex, 76, null, true, txt =>
            {
                f.MatchHex = txt.Trim();
                ScheduleLiveSync();
            }, placeholder: "任意", hexMode: true));

            var hint = new TextBlock
            {
                Text = "用于自动应答与字段曲线过滤",
                ToolTip = "用于自动应答与字段曲线过滤",
                FontSize = 11.5,
                TextTrimming = TextTrimming.CharacterEllipsis,
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(4, 2, 0, 2),
            };
            hint.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");
            wrap.Children.Add(hint);

            return wrap;
        }

        if (f.Kind == "length")
        {
            var wrap = new WrapPanel { VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(4, 0, 4, 0) };

            wrap.Children.Add(MakeInlineLabeledInput("宽", f.Size.ToString(CultureInfo.InvariantCulture), 42, "B", true, txt =>
            {
                if (int.TryParse(txt.Trim(), out var v) && v is >= 1 and <= 4)
                {
                    f.Size = v;
                    ScheduleLiveSync();
                }
            }));

            var beBtn = new Button
            {
                Style = (Style)FindResource("AgySubtleButton"),
                Content = f.BigEndian ? "大端 BE" : "小端 LE",
                Height = 26,
                Padding = new Thickness(9, 0, 9, 0),
                Margin = new Thickness(0, 2, 10, 2),
                FontSize = 11.5,
                ToolTip = "点击切换长度域字节序",
            };
            beBtn.SetResourceReference(Control.FontFamilyProperty, "MonoFont");
            beBtn.Click += (_, _) =>
            {
                f.BigEndian = !f.BigEndian;
                beBtn.Content = f.BigEndian ? "大端 BE" : "小端 LE";
                NotifyLiveSync();
            };
            wrap.Children.Add(beBtn);

            var scopePanel = new StackPanel
            {
                Orientation = Orientation.Horizontal,
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(0, 2, 10, 2),
            };
            var scopeLbl = new TextBlock { Text = "口径", FontSize = 11.5, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 5, 0) };
            scopeLbl.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");
            scopePanel.Children.Add(scopeLbl);

            var scopeCombo = new ComboBox
            {
                ItemsSource = LengthScopeOptions,
                Width = 112,
                Height = 26,
                MinWidth = 0,
                FontSize = 11.5,
            };
            SelectOption(scopeCombo, NormalizeLengthScope(f.LengthScope), "payload");
            scopeCombo.SelectionChanged += (_, _) =>
            {
                if (scopeCombo.SelectedItem is OptionItem opt)
                {
                    f.LengthScope = opt.Value;
                    NotifyLiveSync();
                }
            };
            scopePanel.Children.Add(scopeCombo);
            wrap.Children.Add(scopePanel);

            wrap.Children.Add(MakeInlineLabeledInput("补偿", f.LengthOffset.ToString(CultureInfo.InvariantCulture), 46, null, true, txt =>
            {
                if (int.TryParse(txt.Trim(), out var v) && v is >= -64 and <= 64)
                {
                    f.LengthOffset = v;
                    ScheduleLiveSync();
                }
            }));

            return wrap;
        }

        // data（载荷段）：定界方式说明 + 固定长度输入 + 载荷解析子字段胶囊 + 内联添加表
        var root = new StackPanel { Margin = new Thickness(4, 0, 4, 0) };
        var topWrap = new WrapPanel { VerticalAlignment = VerticalAlignment.Center };

        bool hasLength = t.Fields.Any(x => x.Kind == "length");
        string badgeText = FormatDataFramingBadgeText(t, f, hasLength);

        var badge = new Border
        {
            CornerRadius = new CornerRadius(10),
            Padding = new Thickness(9, 3, 9, 3),
            Margin = new Thickness(0, 2, 8, 2),
        };
        badge.SetResourceReference(Border.BackgroundProperty, "FillBrush");
        var badgeTb = new TextBlock
        {
            Text = badgeText,
            ToolTip = badgeText,
            FontSize = 11.5,
            FontWeight = FontWeights.Medium,
            TextTrimming = TextTrimming.CharacterEllipsis,
        };
        badgeTb.SetResourceReference(TextBlock.ForegroundProperty, "TextBrush");
        badge.Child = badgeTb;
        _dataFieldBadges.Add((f, badgeTb));
        topWrap.Children.Add(badge);

        if (t.FramingMode == "fixed" || (!hasLength && !f.ScanToFooter && t.FramingMode is not ("footer" or "timeout")))
        {
            topWrap.Children.Add(MakeInlineLabeledInput("固定长度", f.DataFixedSize.ToString(CultureInfo.InvariantCulture), 48, "B", true, txt =>
            {
                if (int.TryParse(txt.Trim(), out var v) && v is >= 0 and <= 4096)
                {
                    f.DataFixedSize = v;
                    ScheduleLiveSync();
                }
            }));
        }

        root.Children.Add(topWrap);

        var subBarSep = new Border
        {
            BorderThickness = new Thickness(0, 1, 0, 0),
            Margin = new Thickness(0, 5, 0, 5),
        };
        subBarSep.SetResourceReference(Border.BorderBrushProperty, "SeparatorBrush");
        root.Children.Add(subBarSep);

        var subWrap = new WrapPanel { VerticalAlignment = VerticalAlignment.Center };
        f.SubFields ??= new List<PayloadSubField>();

        if (f.SubFields.Count == 0)
        {
            var emptyHint = new TextBlock
            {
                Text = "可定义载荷子字段用于测试台物理量解码",
                ToolTip = "可定义载荷子字段用于测试台物理量解码",
                FontSize = 11,
                TextTrimming = TextTrimming.CharacterEllipsis,
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(0, 2, 8, 2),
            };
            emptyHint.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");
            subWrap.Children.Add(emptyHint);
        }
        else
        {
            for (int si = 0; si < f.SubFields.Count; si++)
            {
                int sfIdx = si;
                var sf = f.SubFields[si];
                bool isEditingThis = _openSubFieldAddIdx == idx && _editingSubFieldIdx == sfIdx;
                subWrap.Children.Add(BuildSubFieldChip(
                    sf,
                    isEditingThis,
                    onEdit: () =>
                    {
                        if (_openSubFieldAddIdx == idx && _editingSubFieldIdx == sfIdx)
                        {
                            _openSubFieldAddIdx = -1;
                            _editingSubFieldIdx = -1;
                        }
                        else
                        {
                            _openSubFieldAddIdx = idx;
                            _editingSubFieldIdx = sfIdx;
                        }
                        RenderFields();
                    },
                    onRemove: () =>
                    {
                        f.SubFields.RemoveAt(sfIdx);
                        if (_openSubFieldAddIdx == idx)
                        {
                            if (_editingSubFieldIdx == sfIdx)
                            {
                                _openSubFieldAddIdx = -1;
                                _editingSubFieldIdx = -1;
                            }
                            else if (_editingSubFieldIdx > sfIdx)
                            {
                                _editingSubFieldIdx--;
                            }
                        }
                        RenderFields();
                        NotifyLiveSync();
                    }));
            }
        }

        var addSfBtn = new Button
        {
            Style = (Style)FindResource("AgySubtleButton"),
            Height = 23,
            Padding = new Thickness(8, 0, 8, 0),
            Margin = new Thickness(0, 2, 0, 2),
        };
        var addSfStack = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
        var plusIco = new LineIcon { Data = TryFindResource("IcoPlus") as Geometry, Size = 10.5, Margin = new Thickness(0, 0, 4, 0) };
        plusIco.SetResourceReference(TextElement.ForegroundProperty, "TextBrush");
        addSfStack.Children.Add(plusIco);
        addSfStack.Children.Add(new TextBlock { Text = "解析字段", FontSize = 11 });
        addSfBtn.Content = addSfStack;
        addSfBtn.Click += (_, _) =>
        {
            if (_openSubFieldAddIdx == idx && _editingSubFieldIdx < 0)
            {
                _openSubFieldAddIdx = -1;
            }
            else
            {
                _openSubFieldAddIdx = idx;
                _editingSubFieldIdx = -1;
            }
            RenderFields();
        };
        subWrap.Children.Add(addSfBtn);
        root.Children.Add(subWrap);

        if (_openSubFieldAddIdx == idx)
            root.Children.Add(BuildAddSubFieldForm(t, f, _editingSubFieldIdx));

        return root;
    }

    private static string FormatDataFramingBadgeText(FrameTemplate t, FrameField f, bool hasLength) => t.FramingMode switch
    {
        "fixed" => "按固定载荷长定界",
        "footer" => string.IsNullOrWhiteSpace(t.Footer) ? "扫描至帧尾" : $"扫描至帧尾 ({t.Footer.Trim()})",
        "timeout" => $"空闲 {t.TimeoutMs}ms 截断至校验前",
        _ => hasLength ? "由长度域界定" : (f.ScanToFooter ? "扫描至帧尾" : "固定载荷长"),
    };

    private void UpdateDataFieldBadgesInPlace()
    {
        var t = Current;
        if (t is null || _dataFieldBadges.Count == 0) return;
        bool hasLength = t.Fields.Any(x => x.Kind == "length");
        for (var i = 0; i < _dataFieldBadges.Count; i++)
        {
            var (field, badgeTb) = _dataFieldBadges[i];
            var txt = FormatDataFramingBadgeText(t, field, hasLength);
            if (badgeTb.Text != txt)
                badgeTb.Text = txt;
        }
    }

    private Border BuildSubFieldChip(PayloadSubField sf, bool isEditing, Action onEdit, Action onRemove)
    {
        var chip = new Border
        {
            CornerRadius = new CornerRadius(11),
            Padding = new Thickness(8, 2, 4, 2),
            Margin = new Thickness(0, 2, 5, 2),
            BorderThickness = new Thickness(isEditing ? 1.4 : 1),
            Cursor = Cursors.Hand,
            ToolTip = "点击原位编辑该载荷子字段",
        };
        chip.SetResourceReference(Border.BackgroundProperty, "TintBgBrush");
        chip.SetResourceReference(Border.BorderBrushProperty, isEditing ? "AccentBrush" : "SeparatorBrush");

        var sp = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };

        var nm = new TextBlock { Text = sf.Name, FontWeight = FontWeights.SemiBold, FontSize = 11, VerticalAlignment = VerticalAlignment.Center };
        nm.SetResourceReference(TextBlock.FontFamilyProperty, "MonoFont");
        nm.SetResourceReference(TextBlock.ForegroundProperty, "TintTextBrush");
        sp.Children.Add(nm);

        bool isAscii = string.Equals(sf.DataType, "ascii", StringComparison.OrdinalIgnoreCase);
        string lenPart = isAscii ? (sf.Length > 0 ? $"[{sf.Length}B]" : "[→尾]") : "";
        string scalePart = !isAscii && Math.Abs(sf.Scale - 1.0) > 1e-12 ? $"×{sf.Scale.ToString(CultureInfo.InvariantCulture)}" : "";
        string unitPart = string.IsNullOrWhiteSpace(sf.Unit) ? "" : $" {sf.Unit.Trim()}";
        var spec = new TextBlock
        {
            Text = $":{sf.DataType}{lenPart}@{sf.Offset}{scalePart}{unitPart}",
            FontSize = 11,
            VerticalAlignment = VerticalAlignment.Center,
        };
        spec.SetResourceReference(TextBlock.FontFamilyProperty, "MonoFont");
        spec.SetResourceReference(TextBlock.ForegroundProperty, "TextBrush");
        sp.Children.Add(spec);

        var rmBtn = new Button
        {
            Style = (Style)FindResource("BorderlessIconButton"),
            Width = 17,
            Height = 17,
            Margin = new Thickness(4, 0, 0, 0),
            ToolTip = "移除子字段",
        };
        UiProps.SetIconData(rmBtn, TryFindResource("IcoXmark") as Geometry);
        UiProps.SetIconSize(rmBtn, 9);
        rmBtn.Click += (_, e) =>
        {
            e.Handled = true;
            onRemove();
        };
        sp.Children.Add(rmBtn);

        chip.MouseLeftButtonUp += (_, e) =>
        {
            if (e.OriginalSource is DependencyObject dep)
            {
                for (var cur = dep; cur is not null && !ReferenceEquals(cur, chip); cur = VisualTreeHelper.GetParent(cur))
                {
                    if (cur is Button) return;
                }
            }
            e.Handled = true;
            onEdit();
        };

        chip.Child = sp;
        return chip;
    }

    private Border BuildAddSubFieldForm(FrameTemplate t, FrameField dataField, int editingIdx)
    {
        var editing = editingIdx >= 0 && editingIdx < dataField.SubFields.Count
            ? dataField.SubFields[editingIdx]
            : null;

        int nextOff = dataField.SubFields.Count > 0
            ? dataField.SubFields.Max(x => x.Offset + Math.Max(1, x.ByteWidth))
            : 0;

        var form = new Border
        {
            Style = (Style)FindResource("SubCardBorder"),
            Padding = new Thickness(8, 6, 8, 6),
            Margin = new Thickness(0, 6, 0, 0),
        };

        var wrap = new WrapPanel { VerticalAlignment = VerticalAlignment.Center };

        var nameBox = new TextBox
        {
            Style = (Style)FindResource("CompactTextBox"),
            Text = editing?.Name ?? string.Empty,
            Width = 72,
            Height = 25,
            Margin = new Thickness(0, 2, 5, 2),
        };
        UiProps.SetPlaceholder(nameBox, "字段名");

        var initialType = editing is not null && SubFieldDataTypes.Contains(editing.DataType)
            ? editing.DataType
            : "i16";
        var typeCombo = new ComboBox
        {
            ItemsSource = SubFieldDataTypes,
            SelectedItem = initialType,
            Width = 68,
            Height = 25,
            MinWidth = 0,
            FontSize = 11,
            Margin = new Thickness(0, 2, 5, 2),
        };
        typeCombo.SetResourceReference(Control.FontFamilyProperty, "MonoFont");

        var offBox = new TextBox
        {
            Style = (Style)FindResource("CompactTextBox"),
            Text = (editing?.Offset ?? nextOff).ToString(CultureInfo.InvariantCulture),
            Width = 46,
            Height = 25,
            Margin = new Thickness(0, 2, 5, 2),
            ToolTip = "载荷内字节偏移（0起）",
        };
        offBox.SetResourceReference(Control.FontFamilyProperty, "MonoFont");

        var lenBox = new TextBox
        {
            Style = (Style)FindResource("CompactTextBox"),
            Text = editing is not null && editing.Length > 0 ? editing.Length.ToString(CultureInfo.InvariantCulture) : string.Empty,
            Width = 58,
            Height = 25,
            Margin = new Thickness(0, 2, 5, 2),
            ToolTip = "ASCII 截断长度（字节；0 或留空 = 读至载荷末尾）",
        };
        lenBox.SetResourceReference(Control.FontFamilyProperty, "MonoFont");
        UiProps.SetPlaceholder(lenBox, "0=末尾");

        bool sfBigEndian = editing?.BigEndian ?? t.DefaultBigEndian;
        var beToggle = new Button
        {
            Style = (Style)FindResource("AgySubtleButton"),
            Content = sfBigEndian ? "BE" : "LE",
            Height = 25,
            Padding = new Thickness(7, 0, 7, 0),
            FontSize = 11,
            Margin = new Thickness(0, 2, 5, 2),
            ToolTip = "子字段字节序",
        };
        beToggle.SetResourceReference(Control.FontFamilyProperty, "MonoFont");
        beToggle.Click += (_, _) =>
        {
            sfBigEndian = !sfBigEndian;
            beToggle.Content = sfBigEndian ? "BE" : "LE";
        };

        var scaleBox = new TextBox
        {
            Style = (Style)FindResource("CompactTextBox"),
            Text = editing is not null ? editing.Scale.ToString(CultureInfo.InvariantCulture) : "1",
            Width = 56,
            Height = 25,
            Margin = new Thickness(0, 2, 5, 2),
            ToolTip = "缩放系数（默认 1）",
        };
        scaleBox.SetResourceReference(Control.FontFamilyProperty, "MonoFont");

        var unitBox = new TextBox
        {
            Style = (Style)FindResource("CompactTextBox"),
            Text = editing?.Unit ?? string.Empty,
            Width = 52,
            Height = 25,
            Margin = new Thickness(0, 2, 6, 2),
        };
        UiProps.SetPlaceholder(unitBox, "单位");

        void SyncTypeControls()
        {
            bool isAscii = string.Equals(typeCombo.SelectedItem as string, "ascii", StringComparison.OrdinalIgnoreCase);
            lenBox.Visibility = isAscii ? Visibility.Visible : Visibility.Collapsed;
            beToggle.Visibility = isAscii ? Visibility.Collapsed : Visibility.Visible;
            scaleBox.Visibility = isAscii ? Visibility.Collapsed : Visibility.Visible;
        }
        SyncTypeControls();
        typeCombo.SelectionChanged += (_, _) => SyncTypeControls();

        var okBtn = new Button
        {
            Style = (Style)FindResource("AgyEmphasisButton"),
            Content = editing is not null ? "更新字段" : "确定",
            Height = 25,
            Padding = new Thickness(10, 0, 10, 0),
            FontSize = 11.5,
            Margin = new Thickness(0, 2, 4, 2),
        };
        okBtn.Click += (_, _) =>
        {
            var nm = nameBox.Text.Trim();
            if (nm.Length == 0)
                nm = editing is { Name.Length: > 0 } ? editing.Name : $"val{dataField.SubFields.Count + 1}";
            var tp = typeCombo.SelectedItem as string ?? "u16";
            bool isAscii = string.Equals(tp, "ascii", StringComparison.OrdinalIgnoreCase);
            int off = int.TryParse(offBox.Text.Trim(), out var ov) && ov >= 0 ? ov : 0;
            int len = isAscii && int.TryParse(lenBox.Text.Trim(), out var lv) && lv >= 0 ? lv : 0;
            double sc = !isAscii
                        && double.TryParse(scaleBox.Text.Trim(), NumberStyles.Float, CultureInfo.InvariantCulture, out var sv)
                        && double.IsFinite(sv)
                ? sv : 1.0;

            if (editing is not null)
            {
                editing.Name = nm;
                editing.DataType = tp;
                editing.Offset = off;
                editing.Length = len;
                editing.BigEndian = sfBigEndian;
                editing.Scale = sc;
                editing.Unit = unitBox.Text.Trim();
            }
            else
            {
                dataField.SubFields.Add(new PayloadSubField
                {
                    Name = nm,
                    DataType = tp,
                    Offset = off,
                    Length = len,
                    BigEndian = sfBigEndian,
                    Scale = sc,
                    Unit = unitBox.Text.Trim(),
                });
            }
            _openSubFieldAddIdx = -1;
            _editingSubFieldIdx = -1;
            RenderFields();
            NotifyLiveSync();
        };

        var cancelBtn = new Button
        {
            Style = (Style)FindResource("AgySubtleButton"),
            Content = "取消",
            Height = 25,
            Padding = new Thickness(8, 0, 8, 0),
            FontSize = 11.5,
            Margin = new Thickness(0, 2, 0, 2),
        };
        cancelBtn.Click += (_, _) =>
        {
            _openSubFieldAddIdx = -1;
            _editingSubFieldIdx = -1;
            RenderFields();
        };

        wrap.Children.Add(nameBox);
        wrap.Children.Add(typeCombo);
        wrap.Children.Add(offBox);
        wrap.Children.Add(lenBox);
        wrap.Children.Add(beToggle);
        wrap.Children.Add(scaleBox);
        wrap.Children.Add(unitBox);
        wrap.Children.Add(okBtn);
        wrap.Children.Add(cancelBtn);

        form.Child = wrap;
        return form;
    }

    private void MoveField(int idx, int delta)
    {
        var t = Current;
        if (t is null) return;
        int next = idx + delta;
        if (next < 0 || next >= t.Fields.Count) return;
        (t.Fields[idx], t.Fields[next]) = (t.Fields[next], t.Fields[idx]);
        _openSubFieldAddIdx = -1;
        _editingSubFieldIdx = -1;
        RenderFields();
        NotifyLiveSync();
    }

    // ---------- 卡片 5：实时报文测试台 ----------

    private void RenderTestBench()
    {
        BenchSegsHost.Children.Clear();
        BenchValsHost.Children.Clear();

        var t = Current;
        if (t is null) return;

        var res = FrameTester.Test(t, TestInput.Text ?? string.Empty);

        BenchBadge.SetResourceReference(Border.BackgroundProperty, res.Ok ? "OkBgBrush" : "DangerBgBrush");
        BenchBadgeText.SetResourceReference(TextBlock.ForegroundProperty, res.Ok ? "OkBrush" : "DangerBrush");
        BenchBadgeText.Text = res.Ok ? $"✓ 校验通过 · {res.TotalBytes} B" : $"✗ {res.Error}";

        if (res.Segments.Count == 0)
        {
            BenchEmptyText.Text = string.IsNullOrEmpty(res.Error) ? "无有效段" : res.Error;
            BenchEmptyText.Visibility = Visibility.Visible;
        }
        else
        {
            BenchEmptyText.Visibility = Visibility.Collapsed;
            foreach (var seg in res.Segments)
            {
                bool isCkOk = seg.Kind == "checksum" && !seg.IsError;
                var (fgBrush, bgBrush, bdBrush) = ResolveBlockBrushes(seg.Kind, seg.IsError, isCkOk);

                var sp = new StackPanel();
                var lbl = new TextBlock
                {
                    Text = seg.Label,
                    FontSize = 10,
                    FontWeight = FontWeights.SemiBold,
                };
                if (seg.IsError)
                    lbl.Foreground = fgBrush;
                else
                    lbl.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");
                sp.Children.Add(lbl);

                var code = new TextBlock
                {
                    Text = seg.DisplayText,
                    FontSize = 11.5,
                    FontWeight = seg.Kind is "cmd" or "length" or "checksum" ? FontWeights.SemiBold : FontWeights.Normal,
                    Margin = new Thickness(0, 2, 0, 0),
                    Foreground = fgBrush,
                };
                code.SetResourceReference(TextBlock.FontFamilyProperty, "MonoFont");
                sp.Children.Add(code);

                var chip = new Border
                {
                    CornerRadius = new CornerRadius(8),
                    Padding = new Thickness(8, 5, 8, 5),
                    Margin = new Thickness(0, 0, 6, 6),
                    MinWidth = 62,
                    Background = bgBrush,
                    BorderBrush = bdBrush,
                    BorderThickness = new Thickness(1),
                    Child = sp,
                    SnapsToDevicePixels = true,
                };
                BenchSegsHost.Children.Add(chip);
            }
        }

        if (res.SubFields.Count > 0)
        {
            BenchValsSep.Visibility = Visibility.Visible;
            BenchValsHost.Visibility = Visibility.Visible;
            foreach (var sf in res.SubFields)
            {
                var pill = new Border
                {
                    CornerRadius = new CornerRadius(11),
                    Padding = new Thickness(10, 3, 10, 3),
                    Margin = new Thickness(0, 0, 6, 4),
                    BorderThickness = new Thickness(1),
                };
                pill.SetResourceReference(Border.BackgroundProperty, "PanelBrush");
                pill.SetResourceReference(Border.BorderBrushProperty, "SeparatorBrush");

                var sp = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
                var nm = new TextBlock { Text = $"{sf.Name} = ", FontSize = 11.5 };
                nm.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");
                sp.Children.Add(nm);

                var val = new TextBlock { Text = sf.ValueText, FontSize = 11.5, FontWeight = FontWeights.SemiBold };
                val.SetResourceReference(TextBlock.FontFamilyProperty, "MonoFont");
                val.SetResourceReference(TextBlock.ForegroundProperty, "TextBrush");
                sp.Children.Add(val);

                if (!string.IsNullOrWhiteSpace(sf.Unit))
                {
                    var un = new TextBlock { Text = $" {sf.Unit}", FontSize = 11.5 };
                    un.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");
                    sp.Children.Add(un);
                }

                pill.Child = sp;
                BenchValsHost.Children.Add(pill);
            }
        }
        else
        {
            BenchValsSep.Visibility = Visibility.Collapsed;
            BenchValsHost.Visibility = Visibility.Collapsed;
        }
    }

    // ---------- 事件处理：模板增删改 & 卡片编辑 ----------

    private void OnAddTemplate(object sender, RoutedEventArgs e)
    {
        FlushPendingSync();
        var t = new FrameTemplate
        {
            Name = $"新协议 {_vm.Templates.Count + 1}",
            Enabled = true,
            Format = "binary",
            FramingMode = "length",
            DefaultBigEndian = true,
            TimeoutMs = 20,
            Header = "AA 55",
            Checksum = "crc16Modbus",
            ChecksumBigEndian = false,
            ChecksumScope = "all",
            MaxFrameLength = 256,
            Fields =
            {
                new FrameField { Kind = "cmd", Label = "命令", Size = 1 },
                new FrameField { Kind = "length", Label = "长度", Size = 1, BigEndian = true, LengthScope = "payload" },
                new FrameField { Kind = "data", Label = "载荷" },
            },
        };
        t.SampleHex = SafeBuildSampleHex(t);
        _vm.Templates.Add(t);
        SetSelectedTemplateSilently(t);
        RenderAll(resetTestInput: true);
        _templateCards.LastOrDefault()?.Card.BringIntoView();
        RaiseTemplatesChangedSafe();
        SetFooterStatus($"已新增模板「{t.Name}」", isError: false);
    }

    private void OnDuplicateTemplate(object sender, RoutedEventArgs e)
    {
        if (Current is null) return;
        FlushPendingSync();
        var json = JsonSerializer.Serialize(Current);
        var copy = JsonSerializer.Deserialize<FrameTemplate>(json);
        if (copy is null) return;
        copy.Name = $"{Current.Name} 副本";
        _vm.Templates.Add(copy);
        SetSelectedTemplateSilently(copy);
        RenderAll(resetTestInput: true);
        _templateCards.LastOrDefault()?.Card.BringIntoView();
        RaiseTemplatesChangedSafe();
        SetFooterStatus($"已复制模板「{copy.Name}」", isError: false);
    }

    private void OnDeleteTemplate(object sender, RoutedEventArgs e)
    {
        if (Current is null) return;
        FlushPendingSync();
        if (_vm.Templates.Count <= 1)
        {
            SetFooterStatus("至少需保留 1 套协议模板", isError: true);
            return;
        }
        int idx = _vm.Templates.IndexOf(Current);
        string name = Current.Name;
        _vm.Templates.Remove(Current);
        SetSelectedTemplateSilently(_vm.Templates[Math.Max(0, idx - 1)]);
        RenderAll(resetTestInput: true);
        RaiseTemplatesChangedSafe();
        SetFooterStatus($"已删除模板「{name}」", isError: false);
    }

    private void OnAddField(object sender, RoutedEventArgs e)
    {
        if (Current is null) return;
        Current.Fields.Add(new FrameField { Kind = "fixed", Size = 1 });
        RenderFields();
        NotifyLiveSync();
    }

    private void EnableSwitch_Changed(object sender, RoutedEventArgs e)
    {
        if (_syncingUi || Current is null) return;
        FlushPendingSync();
        Current.Enabled = EnableSwitch.IsChecked == true;
        _vm.SaveTemplates();
        _vm.RebuildParser();
        SyncTemplateList(silentSwitchSync: false);
        RaiseTemplatesChangedSafe();
        SetFooterStatus($"模板「{Current.Name}」已{(Current.Enabled ? "启用" : "停用")}并行仲裁", isError: false);
    }

    private void NameInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_syncingUi || Current is null) return;
        Current.Name = NameInput.Text;
        ScheduleLiveSync();
    }

    private void FormatSeg_SelectionChanged(object? sender, int index)
    {
        if (_syncingUi || Current is null) return;
        Current.Format = index == 1 ? "ascii" : "binary";
        HeaderLabel.Text = index == 1 ? "帧头 Sync (HEX / 如 24=$)" : "帧头 Sync (HEX)";
        Current.SampleHex = SafeBuildSampleHex(Current);
        _syncingUi = true;
        try { TestInput.Text = Current.SampleHex; }
        finally { _syncingUi = false; }
        NotifyLiveSync();
    }

    private void FramingSeg_SelectionChanged(object? sender, int index)
    {
        if (_syncingUi || Current is null) return;
        Current.FramingMode = index switch
        {
            1 => "fixed",
            2 => "footer",
            3 => "timeout",
            _ => "length",
        };

        string? notice = null;
        if (Current.FramingMode is "fixed" or "footer" or "timeout")
        {
            int removedLen = Current.Fields.RemoveAll(f => f.Kind == "length");
            if (Current.Fields.Count == 0)
            {
                Current.Fields.Add(new FrameField
                {
                    Kind = "data",
                    Label = "载荷数据",
                    DataFixedSize = 4,
                    ScanToFooter = Current.FramingMode == "footer",
                });
            }
            if (removedLen > 0)
            {
                _openSubFieldAddIdx = -1;
                _editingSubFieldIdx = -1;
                var modeLabel = Current.FramingMode switch
                {
                    "fixed" => "固定总长",
                    "footer" => "帧尾定界",
                    "timeout" => "超时分帧",
                    _ => "长度域",
                };
                notice = $"已切换至「{modeLabel}」，自动移除冲突的长度域段";
            }
        }
        else if (!Current.Fields.Any(f => f.Kind == "length"))
        {
            var lenField = new FrameField { Kind = "length", Label = "长度", Size = 1, LengthScope = "payload" };
            int dataIdx = Current.Fields.FindIndex(f => f.Kind == "data");
            if (dataIdx >= 0) Current.Fields.Insert(dataIdx, lenField);
            else Current.Fields.Add(lenField);
            _openSubFieldAddIdx = -1;
            _editingSubFieldIdx = -1;
            notice = "已切换至「长度域」，自动补入 1B 长度域段";
        }

        var dataField = Current.Fields.FirstOrDefault(f => f.Kind == "data");
        if (dataField is not null)
        {
            dataField.ScanToFooter = Current.FramingMode == "footer";
            if (Current.FramingMode == "fixed" && dataField.DataFixedSize < 0)
                dataField.DataFixedSize = 4;
        }

        _syncingUi = true;
        try { UpdateBound2Field(Current); }
        finally { _syncingUi = false; }
        RenderFields();
        NotifyLiveSync(notice);
    }

    private void EndianSeg_SelectionChanged(object? sender, int index)
    {
        if (_syncingUi || Current is null) return;
        Current.DefaultBigEndian = index == 0;
        NotifyLiveSync();
    }

    private void HeaderInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_syncingUi || Current is null) return;
        Current.Header = HeaderInput.Text;
        ScheduleLiveSync();
    }

    private void Bound2Input_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_syncingUi || Current is null) return;
        if (Current.FramingMode == "timeout")
        {
            if (int.TryParse(Bound2Input.Text.Trim(), out var ms) && ms >= 0)
                Current.TimeoutMs = Math.Clamp(ms, 1, 5000);
        }
        else
        {
            Current.Footer = Bound2Input.Text;
        }
        UpdateDataFieldBadgesInPlace();
        ScheduleLiveSync();
    }

    private void MaxLenInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_syncingUi || Current is null) return;
        if (int.TryParse(MaxLenInput.Text.Trim(), out var max) && max is >= 16 and <= 4096)
        {
            Current.MaxFrameLength = max;
            ScheduleLiveSync();
        }
    }

    private void ChecksumCombo_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_syncingUi || Current is null || ChecksumCombo.SelectedItem is not OptionItem opt) return;
        Current.Checksum = opt.Value;
        Current.ChecksumBigEndian = Checksums.WireIsBigEndian(Current.ChecksumAlg);
        _syncingUi = true;
        try
        {
            SelectOption(ChecksumEndianCombo, Current.ChecksumBigEndian ? "be" : "le", "be");
            UpdateChecksumControlStates(Current);
        }
        finally { _syncingUi = false; }
        NotifyLiveSync();
    }

    private void ChecksumEndianCombo_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_syncingUi || Current is null || ChecksumEndianCombo.SelectedItem is not OptionItem opt) return;
        Current.ChecksumBigEndian = opt.Value == "be";
        NotifyLiveSync();
    }

    private void ChecksumScopeCombo_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_syncingUi || Current is null || ChecksumScopeCombo.SelectedItem is not OptionItem opt) return;
        Current.ChecksumScope = opt.Value;
        NotifyLiveSync();
    }

    private void TestInput_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_syncingUi || Current is null) return;
        Current.SampleHex = TestInput.Text;
        ScheduleTestBenchRender();
    }

    private void OnLoadSample(object sender, RoutedEventArgs e)
    {
        if (Current is null) return;
        FlushPendingSync();
        var sample = SafeBuildSampleHex(Current);
        Current.SampleHex = sample;
        _syncingUi = true;
        try { TestInput.Text = sample; }
        finally { _syncingUi = false; }
        RenderTestBench();
        SetFooterStatus("已按当前帧结构重新生成规范示例帧", isError: false);
    }

    private void OnBackToDebug(object sender, RoutedEventArgs e)
    {
        FlushPendingSync();
        WindowCoordinator.Instance.NavigateTo(AppWindowKind.Debug, AppWindowKind.Template);
    }

    private void OnSaveAndBack(object sender, RoutedEventArgs e)
    {
        FlushPendingSync();
        foreach (var t in _vm.Templates)
        {
            try
            {
                t.Validate();
            }
            catch (FormatException ex)
            {
                SetSelectedTemplateSilently(t);
                RenderAll(resetTestInput: true);
                SetFooterStatus($"模板「{t.Name}」校验失败：{ex.Message}", isError: true);
                PulseElement(SecBoundary, isSection: true);
                var owner = Window.GetWindow(this);
                if (owner is not null)
                    MessageBox.Show(owner, $"模板「{t.Name}」校验失败：{ex.Message}", "校验失败",
                        MessageBoxButton.OK, MessageBoxImage.Warning);
                return;
            }
        }

        _vm.SaveTemplates();
        _vm.RebuildParser();
        RaiseTemplatesChangedSafe();
        SetFooterStatus("协议模板已保存并生效", isError: false);
        WindowCoordinator.Instance.NavigateTo(AppWindowKind.Debug, AppWindowKind.Template);
    }

    // ---------- UI 构建与混色辅助 ----------

    private Button MakeMiniIconButton(string iconKey, string tip, bool enabled, Action onClick)
    {
        var btn = new Button
        {
            Style = (Style)FindResource("BorderlessIconButton"),
            Width = 22,
            Height = 22,
            IsEnabled = enabled,
            ToolTip = tip,
            Opacity = enabled ? 1.0 : 0.35,
        };
        UiProps.SetIconData(btn, TryFindResource(iconKey) as Geometry);
        UiProps.SetIconSize(btn, 11.5);
        btn.Click += (_, _) => onClick();
        return btn;
    }

    private StackPanel MakeInlineLabeledInput(
        string label, string value, double width, string? suffix, bool mono,
        Action<string> onChanged, string? placeholder = null, bool hexMode = false)
    {
        var sp = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(0, 2, 10, 2),
        };

        var lbl = new TextBlock
        {
            Text = label,
            FontSize = 11.5,
            VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(0, 0, 5, 0),
        };
        lbl.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");
        sp.Children.Add(lbl);

        var tb = new TextBox
        {
            Style = (Style)FindResource("CompactTextBox"),
            Text = value,
            Width = width,
            Height = 26,
        };
        if (mono) tb.SetResourceReference(Control.FontFamilyProperty, "MonoFont");
        if (!string.IsNullOrEmpty(placeholder)) UiProps.SetPlaceholder(tb, placeholder);
        if (hexMode) HexEditBehavior.SetIsEnabled(tb, true);
        tb.TextChanged += (_, _) => onChanged(tb.Text);
        sp.Children.Add(tb);

        if (!string.IsNullOrEmpty(suffix))
        {
            var sf = new TextBlock
            {
                Text = suffix,
                FontSize = 11.5,
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(4, 0, 0, 0),
            };
            sf.SetResourceReference(TextBlock.ForegroundProperty, "MutedBrush");
            sp.Children.Add(sf);
        }

        return sp;
    }

    private (Brush Fg, Brush Bg, Brush Border) ResolveBlockBrushes(string kind, bool isError, bool isOk)
    {
        var ap = Appearance.Instance;
        var panelBg = Appearance.ParseColorOrDefault(ap.PanelHex, Colors.White);

        static (Brush Fg, Brush Bg, Brush Border) BuildTinted(Color baseColor, Color hostBg, byte bgAlpha, byte bdAlpha)
        {
            var tintColor = Color.FromArgb(bgAlpha, baseColor.R, baseColor.G, baseColor.B);
            var compositedBg = Appearance.BlendOver(tintColor, hostBg);
            var readableFg = Appearance.EnsureContrastColor(baseColor, compositedBg, minRatio: 5.5);
            var fgBrush = new SolidColorBrush(readableFg);
            fgBrush.Freeze();
            return (fgBrush, FrozenTint(baseColor, bgAlpha), FrozenTint(baseColor, bdAlpha));
        }

        static SolidColorBrush BuildContrastFg(Color rawFg, Color rawBg, Color hostBg)
        {
            var compositedBg = rawBg.A == 255 ? rawBg : Appearance.BlendOver(rawBg, hostBg);
            var readableFg = Appearance.EnsureContrastColor(rawFg, compositedBg, minRatio: 5.5);
            var b = new SolidColorBrush(readableFg);
            b.Freeze();
            return b;
        }

        if (isError)
        {
            var err = Appearance.ParseColorOrDefault(ap.ErrHex, Colors.Red);
            return BuildTinted(err, panelBg, 0x1E, 0x85);
        }
        if (isOk)
        {
            var ok = Appearance.ParseColorOrDefault(ap.OkHex, Colors.Green);
            return BuildTinted(ok, panelBg, 0x1A, 0x7A);
        }

        switch (kind)
        {
            case "addr":
                return BuildTinted(Appearance.ParseColorOrDefault(ap.WarnHex, Colors.Orange), panelBg, 0x1A, 0x70);
            case "cmd":
                return BuildTinted(Appearance.ParseColorOrDefault(ap.CmdHex, Colors.Purple), panelBg, 0x1A, 0x70);
            case "length":
                return BuildTinted(Appearance.ParseColorOrDefault(ap.AccentHex, Colors.DodgerBlue), panelBg, 0x1A, 0x70);
            case "checksum":
                return BuildTinted(Appearance.ParseColorOrDefault(ap.TailHex, Colors.DarkOrange), panelBg, 0x1A, 0x74);
            case "data":
            {
                var subCard = Appearance.ParseColorOrDefault(ap.SubCardHex, panelBg);
                var rx = Appearance.ParseColorOrDefault(ap.RxHex, Colors.Black);
                return (BuildContrastFg(rx, subCard, panelBg),
                    (Brush)FindResource("SubCardBrush"),
                    (Brush)FindResource("ControlBorderBrush"));
            }
            case "fixed":
            {
                var subCard = Appearance.ParseColorOrDefault(ap.SubCardHex, panelBg);
                var txt = Appearance.ParseColorOrDefault(ap.TextHex, Colors.Black);
                return (BuildContrastFg(txt, subCard, panelBg),
                    (Brush)FindResource("SubCardBrush"),
                    (Brush)FindResource("ControlBorderBrush"));
            }
            default:
            {
                var fill = Appearance.ParseColorOrDefault(ap.FillHex, panelBg);
                var muted = Appearance.ParseColorOrDefault(ap.MutedHex, Colors.Gray);
                return (BuildContrastFg(muted, fill, panelBg),
                    (Brush)FindResource("FillBrush"),
                    (Brush)FindResource("ControlBorderBrush"));
            }
        }
    }

    private static SolidColorBrush FrozenTint(Color baseColor, byte alpha)
    {
        var b = new SolidColorBrush(Color.FromArgb(alpha, baseColor.R, baseColor.G, baseColor.B));
        b.Freeze();
        return b;
    }

    private static string SafeBuildSampleHex(FrameTemplate t)
    {
        try { return FrameTester.BuildSampleHex(t); }
        catch { return string.Empty; }
    }

    private static void SelectOption(ComboBox combo, string? value, string fallback)
    {
        if (combo.ItemsSource is not IEnumerable<OptionItem> items) return;
        var match = items.FirstOrDefault(x => string.Equals(x.Value, value, StringComparison.OrdinalIgnoreCase))
                 ?? items.FirstOrDefault(x => x.Value == fallback);
        combo.SelectedItem = match;
    }

    private static string NormalizeScope(string? scope) => scope switch
    {
        "afterHeader" => "afterHeader",
        "payload" or "payloadOnly" => "payload",
        _ => "all",
    };

    private static string NormalizeLengthScope(string? scope) => scope switch
    {
        "cmdAndPayload" or "cmdPayload" => "cmdAndPayload",
        "total" or "full" => "total",
        _ => "payload",
    };

    private static string FormatModeShort(FrameTemplate t) => t.FramingMode switch
    {
        "fixed" => "定长",
        "footer" => string.IsNullOrWhiteSpace(t.Footer) ? "帧尾" : $"帧尾 {t.Footer.Trim()}",
        "timeout" => $"超时 {t.TimeoutMs}ms",
        _ => "长度域",
    };

    private static string ChecksumShort(string ck) => ck switch
    {
        "none" => "无校验",
        "xor" => "XOR8",
        "sum8" => "Sum8",
        "crc8" => "CRC8",
        "crc16Modbus" => "CRC16-Modbus",
        "crc16Ccitt" => "CRC16-CCITT",
        "crc32" => "CRC32",
        _ => ck,
    };

    private static string FieldKindTitle(string kind) => kind switch
    {
        "addr" => "地址 Addr",
        "cmd" => "命令 Cmd",
        "length" => "长度 Len",
        "fixed" => "固定 Fixed",
        "data" => "载荷 Payload",
        _ => kind,
    };

    private sealed class TemplateCardBorder : Border
    {
        private readonly Func<string> _getLabel;
        private readonly Action _onInvoke;

        public TemplateCardBorder(Func<string> getLabel, Action onInvoke)
        {
            _getLabel = getLabel;
            _onInvoke = onInvoke;
        }

        internal string Label => _getLabel();

        internal void InvokeFromAutomation()
        {
            if (Dispatcher.CheckAccess())
                _onInvoke();
            else
                Dispatcher.Invoke(_onInvoke);
        }

        protected override AutomationPeer OnCreateAutomationPeer()
            => new TemplateCardAutomationPeer(this);
    }

    private sealed class TemplateCardAutomationPeer : FrameworkElementAutomationPeer, IInvokeProvider
    {
        public TemplateCardAutomationPeer(TemplateCardBorder owner) : base(owner) { }

        protected override AutomationControlType GetAutomationControlTypeCore()
            => AutomationControlType.ListItem;

        protected override string GetClassNameCore() => "TemplateCard";

        protected override string GetNameCore()
            => ((TemplateCardBorder)Owner).Label;

        protected override bool IsControlElementCore() => true;

        protected override bool IsContentElementCore() => true;

        public override object? GetPattern(PatternInterface patternInterface)
            => patternInterface == PatternInterface.Invoke ? this : base.GetPattern(patternInterface);

        public void Invoke()
        {
            if (!IsEnabled()) return;
            ((TemplateCardBorder)Owner).InvokeFromAutomation();
        }
    }
}
