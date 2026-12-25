using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Templates;
using Avalonia.Input;
using Avalonia.Interactivity;
using Avalonia.Layout;
using Avalonia.Media;
using Avalonia.VisualTree;
using Yijian.Core;
using static Yijian.Core.Strings;

namespace Yijian.Ubuntu;

public sealed partial class MainWindow {
    sealed class TaskCardRefs(TaskRow row,Border card,Control topLine,Control bottomLine,Border childBadge) {
        public TaskRow Row => row;
        public Border Card => card;
        public Control TopLine => topLine;
        public Control BottomLine => bottomLine;
        public Border ChildBadge => childBadge;
    }
    string? draggedId;
    Point dragOrigin;
    bool dragging;
    TaskCardRefs? dropHighlight;
    void BuildTaskList(Grid area) {
        taskList=new ListBox{Background=Brushes.Transparent,BorderThickness=new Thickness(0),Padding=new Thickness(0)};
        ScrollViewer.SetHorizontalScrollBarVisibility(taskList,ScrollBarVisibility.Disabled);
        ScrollViewer.SetVerticalScrollBarVisibility(taskList,ScrollBarVisibility.Auto);
        taskList.ItemTemplate=new FuncDataTemplate<TaskRow>((row,scope)=>row==null?new Border():TaskCard(row));
        taskList.AddHandler(PointerPressedEvent,TaskDoubleClick,RoutingStrategies.Tunnel);area.Children.Add(taskList);
    }
    void TaskDoubleClick(object? sender,PointerPressedEventArgs e) {
        if(e.ClickCount!=2||!e.GetCurrentPoint(taskList).Properties.IsLeftButtonPressed)return;
        TaskCardRefs? refs=null;
        for(var v=e.Source as Visual;v!=null&&v!=taskList;v=v.GetVisualParent()) {
            if(v is Control{Tag:"noedit"})return;
            if(v is Grid{Tag:TaskCardRefs r}){refs=r;break;}
        }
        if(refs==null)return;
        draggedId=null;dragging=false;e.Handled=true;EditTask(refs.Row.Task.Id,null);
    }
    Control MakeDropLine(VerticalAlignment align) {
        var line=new Grid{Height=7,VerticalAlignment=align,IsVisible=false,IsHitTestVisible=false};
        line.Children.Add(new Border{Width=7,Height=7,CornerRadius=new CornerRadius(4),HorizontalAlignment=HorizontalAlignment.Left,Background=B("Accent")});
        line.Children.Add(new Border{Height=3,Margin=new Thickness(3,0,2,0),CornerRadius=new CornerRadius(1.5),VerticalAlignment=VerticalAlignment.Center,Background=B("Accent")});
        return line;
    }
    static int LevelIndex(int depth) => depth <= 0 ? 0 : 1 + (depth - 1) % 4;
    Control TaskCard(TaskRow row) {
        var task=row.Task;
        var lvl=LevelIndex(row.Depth);
        var content=new Grid{ColumnDefinitions=new ColumnDefinitions("23,25,*,24,23,9"),MinHeight=28};
        var border=new Border{Margin=new Thickness(0,3),Padding=new Thickness(5,state.Compact?5:11),CornerRadius=new CornerRadius(10),BorderBrush=B($"LevelBorder{lvl}"),BorderThickness=new Thickness(1),Background=B($"LevelCard{lvl}"),Opacity=task.Done?.60:1,Child=content};
        var drag=Btn("⠿","拖动调整顺序，或拖到其他任务上设为子任务",()=>{});drag.Tag="noedit";drag.Cursor=new Cursor(StandardCursorType.SizeAll);drag.Foreground=B("Muted");drag.Padding=new Thickness(2,0);drag.Height=28;
        drag.AddHandler(PointerPressedEvent,(s,e)=>{if(task.Done||!e.GetCurrentPoint(drag).Properties.IsLeftButtonPressed)return;draggedId=task.Id;dragOrigin=e.GetPosition(taskList);dragging=false;e.Pointer.Capture(drag);e.Handled=true;},RoutingStrategies.Tunnel);
        drag.AddHandler(PointerMovedEvent,(s,e)=>DragTask(e),RoutingStrategies.Tunnel);
        drag.AddHandler(PointerReleasedEvent,(s,e)=>DropTask(drag,e),RoutingStrategies.Tunnel);
        drag.PointerCaptureLost+=(s,e)=>{draggedId=null;dragging=false;ClearDropHighlight();};Place(content,drag);
        var check=new CheckBox{IsChecked=task.Done,Height=28,VerticalAlignment=VerticalAlignment.Center,Tag="noedit"};Localize(check,ToolTip.TipProperty,"标记完成");check.Click+=(s,e)=>{store.Complete(task.Id,!task.Done);e.Handled=true;};Place(content,check,0,1);
        var title=new TextBlock{Text=task.Title,Foreground=B("Fg"),TextWrapping=TextWrapping.Wrap,FontSize=13,LineHeight=22,VerticalAlignment=VerticalAlignment.Center,TextDecorations=task.Done?TextDecorations.Strikethrough:null};
        void Toggle(){if(row.HasChildren)store.Collapse(task.Id,!task.Collapsed);}
        var name=Btn("",row.HasChildren?(task.Collapsed?"点击展开子任务":"点击收起子任务"):"双击修改，右键管理任务",Toggle);name.Content=title;name.MinHeight=28;name.Padding=new Thickness(3,0);name.VerticalAlignment=VerticalAlignment.Center;name.HorizontalContentAlignment=HorizontalAlignment.Stretch;Place(content,name,0,2);
        var childBadge=new Border{Background=B("Soft"),BorderBrush=B("Accent"),BorderThickness=new Thickness(1),CornerRadius=new CornerRadius(6),Padding=new Thickness(7,2),Margin=new Thickness(6,0,0,0),HorizontalAlignment=HorizontalAlignment.Right,VerticalAlignment=VerticalAlignment.Center,IsVisible=false,IsHitTestVisible=false,Child=new TextBlock{Text="↳ "+T("设为子任务"),FontSize=10,FontWeight=FontWeight.SemiBold,Foreground=B("Accent")}};
        Place(content,childBadge,0,2);
        var arrow=Btn(row.HasChildren?(task.Collapsed?"▸":"▾"):"",row.HasChildren?(task.Collapsed?"点击展开子任务":"点击收起子任务"):"右键管理任务",Toggle);arrow.Tag="noedit";arrow.Padding=new Thickness(2,0);arrow.Height=28;arrow.Foreground=B("Muted");Place(content,arrow,0,3);
        var more=Btn("⋯","任务菜单",()=>{var menu=TaskMenu(task.Id);menu.Open(border);});more.Tag="noedit";more.Padding=new Thickness(2,0);more.Height=28;more.Foreground=B("Muted");Place(content,more,0,4);
        var marker=new Border{Width=4,MinHeight=14,Margin=new Thickness(3,2,2,2),CornerRadius=new CornerRadius(2),Background=B($"LevelMarker{lvl}"),VerticalAlignment=VerticalAlignment.Stretch,IsHitTestVisible=false,Tag="noedit"};
        Place(content,marker,0,5);
        border.ContextMenu=TaskMenu(task.Id);
        var topLine=MakeDropLine(VerticalAlignment.Top);
        var bottomLine=MakeDropLine(VerticalAlignment.Bottom);
        var refs=new TaskCardRefs(row,border,topLine,bottomLine,childBadge);
        var inner=new Grid{Margin=new Thickness(12+Math.Min(row.Depth,10)*18,0,12,0)};
        inner.Children.Add(border);inner.Children.Add(topLine);inner.Children.Add(bottomLine);
        var outer=new Grid{Tag=refs,Background=Brushes.Transparent};
        outer.Children.Add(inner);
        return outer;
    }
    void RefreshTasks() {
        if(taskList==null)return;
        taskList.ItemsSource=store.Visible(state.ShowCompleted);
        var all=store.Snapshot().Tasks;var done=all.Count(t=>t.Done);count.Text=(all.Count-done).ToString(Strings.Current.Culture);
        progressText.Text=F("已完成 {0} / {1} 件事",done,all.Count);progress.Value=all.Count==0?0:done*100.0/all.Count;
        empty.IsVisible=taskList.ItemCount==0;completedFilter.IsChecked=state.ShowCompleted;
    }
    ContextMenu TaskMenu(string id) {
        var menu=PopupMenu();var task=store.Snapshot().Tasks.First(t=>t.Id==id);
        void Add(string key,string icon,Action action,bool danger=false){var item=new MenuItem{Header=T(key),Icon=new TextBlock{Text=icon,Foreground=B(danger?"Danger":"Muted")}};if(danger)item.Classes.Add("danger");item.Click+=(s,e)=>{action();e.Handled=true;};menu.Items.Add(item);}
        Add("创建子任务","＋",()=>EditTask(null,id));if(!task.Done)Add("标记任务为已完成","✓",()=>store.Complete(id,true));Add("修改任务","✎",()=>EditTask(id,null));
        Add("复制任务文字","⧉",async()=>{if(Clipboard!=null)await Clipboard.SetTextAsync(task.Title);});menu.Items.Add(new Separator());
        Add("删除任务","×",()=>store.Remove(id),true);return menu;
    }
    void UpdateTaskUndo(){if(taskUndoButton==null)return;var enabled=store.CanUndo;taskUndoButton.IsEnabled=enabled;taskUndoButton.Foreground=B(enabled?"Accent":"Muted");taskUndoButton.Background=enabled?B("Soft"):Brushes.Transparent;taskUndoButton.Cursor=new Cursor(enabled?StandardCursorType.Hand:StandardCursorType.Arrow);}
    void UndoTask(){try{if(store.Undo())ai.Clear();}catch(ArgumentException ex){ReportError(ex.Message);}}

    // Pointer capture keeps drag behavior local to this list, under both X11 and Wayland.
    // Only realized cards are inspected; the virtualized list does not retain off-screen cards.
    (TaskCardRefs? Target,TaskDropMode Mode) DropTarget(Point point) {
        if(draggedId==null||!new Rect(taskList.Bounds.Size).Contains(point))return(null,TaskDropMode.Inside);
        foreach(var container in taskList.GetVisualDescendants().OfType<Grid>()) {
            if(container.Tag is not TaskCardRefs refs)continue;
            var origin=container.TranslatePoint(default,taskList);
            if(!origin.HasValue||!new Rect(origin.Value,container.Bounds.Size).Contains(point))continue;
            var mode=TaskStore.ResolveDropMode(point.Y-origin.Value.Y,container.Bounds.Height);
            return store.CanDrop(draggedId,refs.Row.Task.Id,mode)?(refs,mode):(null,mode);
        }
        return(null,TaskDropMode.Inside);
    }
    void ClearDropHighlight() {
        if(dropHighlight==null)return;
        var lvl=LevelIndex(dropHighlight.Row.Depth);
        dropHighlight.Card.Background=B($"LevelCard{lvl}");
        dropHighlight.Card.BorderBrush=B($"LevelBorder{lvl}");
        dropHighlight.Card.BorderThickness=new Thickness(1);
        dropHighlight.Card.Padding=new Thickness(5,state.Compact?5:11);
        dropHighlight.TopLine.IsVisible=false;
        dropHighlight.BottomLine.IsVisible=false;
        dropHighlight.ChildBadge.IsVisible=false;
        dropHighlight=null;
    }
    void ApplyDropHighlight(TaskCardRefs refs,TaskDropMode mode) {
        if(dropHighlight!=null&&dropHighlight!=refs)ClearDropHighlight();
        dropHighlight=refs;
        var inside=mode==TaskDropMode.Inside;
        var lvl=LevelIndex(refs.Row.Depth);
        refs.Card.Background=B(inside?"DropBright":$"LevelCard{lvl}");
        refs.Card.BorderBrush=B(inside?"Accent":$"LevelBorder{lvl}");
        refs.Card.BorderThickness=new Thickness(inside?2:1);
        refs.Card.Padding=inside?new Thickness(4,state.Compact?4:10):new Thickness(5,state.Compact?5:11);
        refs.TopLine.IsVisible=mode==TaskDropMode.Before;
        refs.BottomLine.IsVisible=mode==TaskDropMode.After;
        refs.ChildBadge.IsVisible=inside;
    }
    void DragTask(PointerEventArgs e) {
        if(draggedId==null||!e.GetCurrentPoint(taskList).Properties.IsLeftButtonPressed)return;
        var point=e.GetPosition(taskList);if(!dragging&&Math.Abs(point.Y-dragOrigin.Y)<6&&Math.Abs(point.X-dragOrigin.X)<6)return;
        dragging=true;
        var(target,mode)=DropTarget(point);
        if(target!=null)ApplyDropHighlight(target,mode);else ClearDropHighlight();
        var scroll=taskList.GetVisualDescendants().OfType<ScrollViewer>().FirstOrDefault();
        if(scroll!=null&&(point.Y<28||point.Y>taskList.Bounds.Height-28))scroll.Offset=new Vector(scroll.Offset.X,Math.Clamp(scroll.Offset.Y+(point.Y<28?-16:16),0,Math.Max(0,scroll.Extent.Height-scroll.Viewport.Height)));
        e.Handled=true;
    }
    void DropTask(Button handle,PointerReleasedEventArgs e) {
        var id=draggedId;var(target,mode)=dragging?DropTarget(e.GetPosition(taskList)):(null,TaskDropMode.Inside);
        draggedId=null;dragging=false;ClearDropHighlight();e.Pointer.Capture(null);
        if(id!=null&&target!=null){try{store.DropMove(id,target.Row.Task.Id,mode);}catch(ArgumentException ex){ReportError(ex.Message);}}
        e.Handled=true;
    }
}
