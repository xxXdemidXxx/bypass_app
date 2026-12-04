using System;
using System.Drawing;
using System.Linq;
using System.Windows.Forms;

namespace ZapretDesktop {
    internal sealed class ScrollPage : Panel {
        readonly Panel viewport;
        readonly SlimScroll scrollbar;
        internal readonly Panel Content;
        bool arranging;

        internal ScrollPage(Padding padding) {
            DoubleBuffered=true;
            ResizeRedraw=true;
            BackColor=Theme.Background;
            Content=new SmoothPanel{Padding=padding};
            viewport=new SmoothPanel();
            viewport.Controls.Add(Content);
            scrollbar=new SlimScroll{BackColor=Theme.Background,Visible=false,TabStop=false,AccessibleName="Прокрутка страницы",WheelStep=(int)(120*Theme.SystemScale)};
            Controls.Add(viewport);
            Controls.Add(scrollbar);
            Content.Layout+=(s,e)=>Arrange();
            scrollbar.Changed+=value=>Content.Top=-value;
            TrackFocus(Content,true);
        }

        protected override void OnLayout(LayoutEventArgs e) {
            base.OnLayout(e);
            Arrange();
        }
        protected override void OnVisibleChanged(EventArgs e) {
            base.OnVisibleChanged(e);
            Arrange();
        }

        void Arrange() {
            if(scrollbar==null || arranging || !Visible)return;
            arranging=true;
            try {
                viewport.Bounds=new Rectangle(0,0,Math.Max(0,ClientSize.Width-scrollbar.Width),ClientSize.Height);
                Content.Width=viewport.Width;
                int height=Content.Padding.Vertical+Content.Controls.Cast<Control>().Where(c=>c.Visible).Sum(c=>c.Height);
                Content.Height=Math.Max(height,viewport.Height);
                scrollbar.SetBounds(viewport.Right,Content.Padding.Top,scrollbar.Width,Math.Max(0,viewport.Height-Content.Padding.Vertical));
                scrollbar.SetRange(Content.Height-viewport.Height,viewport.Height,scrollbar.Value);
                Content.Top=-scrollbar.Value;
            } finally {arranging=false;}
        }

        protected override void OnMouseWheel(MouseEventArgs e) {
            if(scrollbar.Visible) {
                scrollbar.ScrollWheel(e.Delta);
                var handled=e as HandledMouseEventArgs;
                if(handled!=null)handled.Handled=true;
            }
            base.OnMouseWheel(e);
        }

        protected override bool ProcessCmdKey(ref Message msg,Keys keyData) {
            if(scrollbar.Visible && (keyData==Keys.PageDown || keyData==Keys.PageUp)) {
                scrollbar.Value+=keyData==Keys.PageDown?viewport.Height:-viewport.Height;
                return true;
            }
            return base.ProcessCmdKey(ref msg,keyData);
        }

        internal void Reveal(Control control) {
            if(!scrollbar.Visible || !control.Visible || !Content.Contains(control))return;
            int top=viewport.PointToClient(control.PointToScreen(Point.Empty)).Y;
            if(top<0)scrollbar.Value+=top;
            else if(top+control.Height>viewport.Height)scrollbar.Value+=Math.Min(top,top+control.Height-viewport.Height);
        }

        void RevealFocused(object sender,EventArgs e){Reveal((Control)sender);}
        void TrackAdded(object sender,ControlEventArgs e){TrackFocus(e.Control,true);}
        void TrackRemoved(object sender,ControlEventArgs e){TrackFocus(e.Control,false);}
        void TrackFocus(Control control,bool subscribe) {
            if(subscribe) {
                control.GotFocus+=RevealFocused;control.ControlAdded+=TrackAdded;control.ControlRemoved+=TrackRemoved;
            } else {
                control.GotFocus-=RevealFocused;control.ControlAdded-=TrackAdded;control.ControlRemoved-=TrackRemoved;
            }
            foreach(Control child in control.Controls)TrackFocus(child,subscribe);
        }
    }
}
