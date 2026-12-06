using System.Windows;
using System.Windows.Controls;

namespace SerialTool.App.Controls;

/// <summary>水平零期望宽装饰器：向父容器申报 0 期望宽度以杜绝超长文本或瞬态统计撑大外层布局槽，
/// 同时将父容器实际分配的有限宽度原样传递给子元素以正常触发星号列分配与省略号截断。</summary>
public sealed class ZeroWidthDecorator : Decorator
{
    protected override Size MeasureOverride(Size constraint)
    {
        var child = Child;
        if (child is null)
            return default;

        var w = double.IsInfinity(constraint.Width) ? 0.0 : Math.Max(0.0, constraint.Width);
        var h = double.IsInfinity(constraint.Height) ? double.PositiveInfinity : Math.Max(0.0, constraint.Height);
        child.Measure(new Size(w, h));
        return new Size(0.0, child.DesiredSize.Height);
    }

    protected override Size ArrangeOverride(Size arrangeSize)
    {
        Child?.Arrange(new Rect(new Point(0, 0), arrangeSize));
        return arrangeSize;
    }
}
