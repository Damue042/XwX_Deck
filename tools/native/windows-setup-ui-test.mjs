// Render the actual NSIS pages without installing, launching Deck, or changing registration.
import assert from 'node:assert/strict';
import {mkdtemp,mkdir,readFile,writeFile,copyFile} from 'node:fs/promises';
import {join,resolve} from 'node:path';
import {tmpdir} from 'node:os';
import {spawnSync} from 'node:child_process';
import {buildWindowsSetup,windowsNsis} from './windows-nsis.mjs';

if(process.platform!=='win32')throw Error('Windows Setup presentation requires Windows.');
const root=resolve(import.meta.dirname,'../..');
const work=await mkdtemp(join(tmpdir(),'xwx-setup-presentation-'));
process.env.XWX_NSIS_HOME=await windowsNsis(root);
console.log(work);
await writeFile(join(work,'.xwx-setup-ui-test'),'presentation-only; no installation\n');
const version=JSON.parse(await readFile(join(root,'package.json'),'utf8')).version;
const binary=join(root,'release/XwX Deck.exe');
const template=await readFile(join(root,'tools/native/windows-setup.nsi'),'utf8');
const skin=await readFile(join(root,'tools/native/windows-setup-skin.cpp'),'utf8');
function replaceOnce(source,pattern,replacement){assert.equal([...source.matchAll(new RegExp(pattern.source,'g'))].length,1);return source.replace(pattern,replacement);}
let preview=replaceOnce(template,/Function \.onInit\r?\n[\s\S]*?FunctionEnd/,String.raw`Function .onInit
  System::Call 'user32::SetThreadDpiAwarenessContext(p -4) p .r0'
  SetAutoClose true
  InitPluginsDir
  StrCpy $Stage 9
  StrCpy $OperationName "安装"
  StrCpy $INSTDIR "$LOCALAPPDATA\Programs\XwX Deck"
  StrCpy $LogPath "$TEMP\XwXDeck-setup-fixture.log"
  File /oname=$PLUGINSDIR\XwXSetupSkin.dll "@@SKIN@@"
FunctionEnd`);
preview=replaceOnce(preview,/Function InstallLeave\r?\n[\s\S]*?FunctionEnd/,'Function InstallLeave\nFunctionEnd');
preview=replaceOnce(preview,/Function FinishLeave\r?\n[\s\S]*?FunctionEnd/,String.raw`Function FinishLeave
  SendMessage $DesktopCheck 0x00F0 0 0 $1
  StrCmp $1 1 0 skip_fixture_shortcut
  FileOpen $0 "$EXEDIR\shortcut-clicked.txt" w
  FileWrite $0 "explicit desktop option"
  FileClose $0
skip_fixture_shortcut:
  SendMessage $LaunchCheck 0x00F0 0 0 $1
  StrCmp $1 1 0 finish_fixture
  FileOpen $0 "$EXEDIR\launch-clicked.txt" w
  FileWrite $0 "explicit launch option"
  FileClose $0
finish_fixture:
FunctionEnd`);
preview=replaceOnce(preview,/Section "XwX Deck"\r?\n[\s\S]*?\r?\nSectionEnd/,'Section "Presentation only"\n  DetailPrint "正在安装 XwX Deck…"\n  Sleep 1800\nSectionEnd');
const harness=String.raw`
$ErrorActionPreference='Stop'
Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
public static class SetupPresentation {
 [StructLayout(LayoutKind.Sequential)] public struct Rect {public int Left,Top,Right,Bottom;}
 [StructLayout(LayoutKind.Sequential)] public struct Point {public int X,Y;}
 [StructLayout(LayoutKind.Sequential)] public struct GuiInfo {public uint cbSize,flags;public IntPtr active,focus,capture,menu,move,caret;public Rect caretRect;}
 [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint thread,ref GuiInfo info);
 delegate bool EnumProc(IntPtr w,IntPtr p);
 [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f,IntPtr p);
 [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr w,EnumProc f,IntPtr p);
 [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr w,out uint p);
 [DllImport("user32.dll")] static extern IntPtr GetParent(IntPtr w);
 [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr w,int id);
 [DllImport("user32.dll")] static extern int GetDlgCtrlID(IntPtr w);
 [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr w,int id);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr GetProp(IntPtr w,string name);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern bool SetProp(IntPtr w,string name,IntPtr value);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr RemoveProp(IntPtr w,string name);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr w,System.Text.StringBuilder text,int capacity);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern bool SetWindowText(IntPtr w,string text);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr w,System.Text.StringBuilder name,int capacity);
 [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr w,int show);
 [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr w,out Rect r);
 [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr w,out Rect r);
 [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr w,ref Point p);
 [DllImport("user32.dll")] static extern IntPtr GetSystemMenu(IntPtr w,bool reset);
 [DllImport("user32.dll")] static extern uint GetMenuState(IntPtr menu,uint id,uint flags);
 [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr w);
 [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr w);
 [DllImport("user32.dll")] static extern bool InvalidateRect(IntPtr w,IntPtr r,bool erase);
 [DllImport("user32.dll")] static extern bool UpdateWindow(IntPtr w);
 [DllImport("user32.dll")] static extern IntPtr SendMessage(IntPtr w,uint m,IntPtr a,IntPtr b);
 [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr w,IntPtr dc,uint flags);
 [DllImport("user32.dll")] static extern bool PostMessage(IntPtr w,uint m,IntPtr a,IntPtr b);
 [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
 [DllImport("user32.dll")] static extern IntPtr GetWindowDpiAwarenessContext(IntPtr w);
 [DllImport("user32.dll")] static extern bool AreDpiAwarenessContextsEqual(IntPtr a,IntPtr b);
 static int scale;
 static readonly List<string> checks=new List<string>();
 static int Px(int n){return (n*scale+48)/96;}
 static void Check(bool value,string name){if(!value)throw new Exception(name);checks.Add(name);}
 static IntPtr Packed(int x,int y){return new IntPtr((y<<16)|(x&65535));}
 static Rect Bounds(IntPtr w){Rect r;GetWindowRect(w,out r);return r;}
 static string Text(IntPtr w){var text=new System.Text.StringBuilder(2048);GetWindowText(w,text,text.Capacity);return text.ToString();}
 static Rect Client(IntPtr w){Rect r;GetClientRect(w,out r);var p=new Point();ClientToScreen(w,ref p);return new Rect{Left=p.X,Top=p.Y,Right=p.X+r.Right,Bottom=p.Y+r.Bottom};}
 static bool CloseEnabled(IntPtr w){return (GetMenuState(GetSystemMenu(w,false),0xf060,0)&3)==0;}
 static IntPtr Page(IntPtr w){IntPtr found=IntPtr.Zero;EnumChildWindows(w,(c,p)=>{if(GetDlgCtrlID(c)==60002&&IsWindowVisible(c))found=GetParent(c);return true;},IntPtr.Zero);return found;}
 static void Wait(Func<bool> f,string name){for(int i=0;i<200;i++){if(f())return;Thread.Sleep(25);}throw new Exception(name);}
 static Bitmap Capture(IntPtr w,string path){Rect r=Bounds(w);var b=new Bitmap(r.Right-r.Left,r.Bottom-r.Top);using(var g=Graphics.FromImage(b)){g.Clear(Color.White);IntPtr dc=g.GetHdc();bool ok=PrintWindow(w,dc,2);g.ReleaseHdc(dc);if(!ok)throw new Exception("PrintWindow failed");}b.Save(path,ImageFormat.Png);return b;}
 static void SetTheme(IntPtr w,int mode){SetProp(w,"forceTheme",new IntPtr(mode));SendMessage(w,0x1a,IntPtr.Zero,IntPtr.Zero);Thread.Sleep(60);}
 static void Layout(IntPtr w){IntPtr page=Page(w);Rect a=Client(w),b=Bounds(page);Check(b.Left==a.Left&&b.Top==a.Top&&b.Right==a.Right&&b.Bottom==a.Bottom,"page stays aligned with the shared canvas");bool clean=true;EnumChildWindows(w,(c,p)=>{int id=GetDlgCtrlID(c);if(GetParent(c)==w&&IsWindowVisible(c)&&c!=page&&id!=1&&id!=2&&id!=60001)clean=false;return true;},IntPtr.Zero);Check(clean,"wizard headers and separator controls stay hidden");}
 static bool Moving(IntPtr w){uint pid;uint thread=GetWindowThreadProcessId(w,out pid);var info=new GuiInfo{cbSize=(uint)Marshal.SizeOf(typeof(GuiInfo))};return GetGUIThreadInfo(thread,ref info)&&(info.flags&2)!=0&&info.move==w;}
 static void Drag(IntPtr w){
  Rect r=Bounds(w),c=Client(w);int x=c.Left+Px(280),y=c.Top+Px(16);
  Check(SendMessage(w,0x84,IntPtr.Zero,Packed(x,y)).ToInt64()==2,"host top area is a Windows caption");
  Rect close=Bounds(GetDlgItem(w,60001));
  Check(close.Right-close.Left==Px(46)&&close.Bottom-close.Top==Px(32),"close uses the standard full-bleed caption target");
  Check(SendMessage(w,0x84,IntPtr.Zero,Packed((close.Left+close.Right)/2,(close.Top+close.Bottom)/2)).ToInt64()==1,"close target is excluded from caption dragging");
  PostMessage(w,0x112,new IntPtr(0xf010),IntPtr.Zero);Wait(()=>Moving(w),"Windows enters the owned installer move loop");
  PostMessage(w,0x1f,IntPtr.Zero,IntPtr.Zero);Wait(()=>!Moving(w),"Windows exits the owned move loop without global input");
  Check(true,"installer accepts the native Windows move loop");
 }
 public static void Run(string executable,string directory,int dpi,bool uninstall,bool failure,bool running){
  SetThreadDpiAwarenessContext(new IntPtr(-4));scale=dpi;checks.Clear();
  var process=Process.Start(new ProcessStartInfo(executable){UseShellExecute=false});IntPtr w=IntPtr.Zero;
  try{
   Wait(()=>{EnumWindows((c,p)=>{uint pid;GetWindowThreadProcessId(c,out pid);if(pid==process.Id&&IsWindowVisible(c))w=c;return true;},IntPtr.Zero);return w!=IntPtr.Zero&&Page(w)!=IntPtr.Zero;},"fixture did not render");
   SetTheme(w,1);
   if(running){
    string failFlag=Path.Combine(directory,"fail-once.flag");
    File.WriteAllText(failFlag,"1");
    PostMessage(GetDlgItem(w,1),0xf5,IntPtr.Zero,IntPtr.Zero);
    Wait(()=>{IntPtr o=GetDlgItem(w,60020);return o!=IntPtr.Zero&&IsWindowVisible(o);},"running modal did not open");
    IntPtr ov=GetDlgItem(w,60020);
    IntPtr cancelBtn=GetDlgItem(ov,60021),confirmBtn=GetDlgItem(ov,60022);
    Check(cancelBtn!=IntPtr.Zero&&Text(cancelBtn)=="取消","running modal exposes 取消 button");
    Check(confirmBtn!=IntPtr.Zero&&Text(confirmBtn)=="确认","running modal exposes 确认 button");
    Check(!IsWindowVisible(GetDlgItem(w,1)),"background primary action hides behind frosted modal");
    Thread.Sleep(80);
    using(var b=Capture(w,Path.Combine(directory,"running-modal-light.png"))){
     Rect a=Bounds(w),cb=Bounds(confirmBtn);
     int btnMidY=(cb.Top+cb.Bottom)/2-a.Top;
     Check(btnMidY>Px(160)&&btnMidY<Px(260),"modal buttons stay vertically centered within the 520x334 canvas");
     Color bg=b.GetPixel((cb.Left+cb.Right)/2-a.Left,cb.Top-a.Top+Px(4));
     Check(bg.R<60&&bg.G<60&&bg.B<60,"modal confirm button uses solid ink fill in light theme");
    }
    if(dpi==96){
     SetTheme(w,2);Thread.Sleep(80);
     using(var b=Capture(w,Path.Combine(directory,"running-modal-dark.png"))){
      Rect a=Bounds(w),cb=Bounds(confirmBtn);
      Color bg=b.GetPixel((cb.Left+cb.Right)/2-a.Left,cb.Top-a.Top+Px(4));
      Check(bg.R>200&&bg.G>200&&bg.B>200,"modal confirm button uses light ink fill in dark theme");
     }
     SetTheme(w,1);Thread.Sleep(60);
    }
    // Cancel dismisses modal cleanly without showing a red error on the Ready page.
    PostMessage(cancelBtn,0xf5,IntPtr.Zero,IntPtr.Zero);
    Wait(()=>GetDlgItem(w,60020)==IntPtr.Zero,"clicking 取消 dismisses running modal");
    Check(IsWindowEnabled(GetDlgItem(w,1)),"cancelling modal re-enables install primary action");
    bool visibleErr=false;EnumChildWindows(Page(w),(c,p)=>{if(GetProp(c,"error")!=IntPtr.Zero&&IsWindowVisible(c))visibleErr=true;return true;},IntPtr.Zero);
    Check(!visibleErr,"cancelling modal leaves no error text on the Ready page");
    // Re-open and test failure -> inline error -> retry -> closing -> progress -> finish.
    PostMessage(GetDlgItem(w,1),0xf5,IntPtr.Zero,IntPtr.Zero);
    Wait(()=>{IntPtr o=GetDlgItem(w,60020);return o!=IntPtr.Zero&&IsWindowVisible(o);},"running modal re-opens cleanly");
    ov=GetDlgItem(w,60020);cancelBtn=GetDlgItem(ov,60021);confirmBtn=GetDlgItem(ov,60022);
    PostMessage(confirmBtn,0xf5,IntPtr.Zero,IntPtr.Zero);
    Wait(()=>Text(confirmBtn)=="正在关闭…","confirm transitions button to 正在关闭…");
    Check(!IsWindowVisible(cancelBtn),"取消 hides while closing old version");
    Check(!CloseEnabled(w),"window close disables while closing old version");
    if(dpi==96){using(var b=Capture(w,Path.Combine(directory,"running-modal-closing.png"))){}}
    Wait(()=>IsWindowVisible(cancelBtn)&&Text(confirmBtn)=="确认","failed close restores 取消 and 确认 for immediate retry");
    Thread.Sleep(60);
    using(var b=Capture(w,Path.Combine(directory,"running-modal-error-light.png"))){
     Rect a=Bounds(w),c=Client(w);int errInk=0;
     for(int y=c.Top-a.Top+Px(110);y<c.Bottom-a.Top-Px(90);y+=2)for(int x=c.Left-a.Left+Px(60);x<c.Right-a.Left-Px(60);x+=2){Color pxC=b.GetPixel(x,y);if(pxC.R>140&&pxC.G<100&&pxC.B<100)errInk++;}
     Check(errInk>15,"failed close renders inline danger error inside the modal card");
    }
    if(dpi==96){SetTheme(w,2);Thread.Sleep(60);using(var b=Capture(w,Path.Combine(directory,"running-modal-error-dark.png"))){}SetTheme(w,1);Thread.Sleep(60);}
    File.Delete(failFlag);
    PostMessage(confirmBtn,0xf5,IntPtr.Zero,IntPtr.Zero);
    Wait(()=>{IntPtr bar=GetDlgItem(Page(w),1004);return bar!=IntPtr.Zero&&IsWindowVisible(bar);},"confirmed close transitions straight to install progress");
    Wait(()=>CloseEnabled(w)&&Text(GetDlgItem(w,1))=="完成","running modal flow reaches finish page");
    SendMessage(GetDlgItem(w,60001),0xf5,IntPtr.Zero,IntPtr.Zero);
    Check(process.WaitForExit(5000),"running modal fixture exits cleanly");
    File.WriteAllLines(Path.Combine(directory,"checks.txt"),checks);Console.WriteLine("PASS "+checks.Count+" running modal presentation checks at "+dpi+" logical DPI");return;
   }
   Check(AreDpiAwarenessContextsEqual(GetWindowDpiAwarenessContext(w),new IntPtr(-4)),"installer window uses Per Monitor v2 awareness");Layout(w);Drag(w);
   using(var b=Capture(w,Path.Combine(directory,"install.png"))){
    Rect a=Bounds(w),c=Client(w);int ox=c.Left-a.Left,oy=c.Top-a.Top;
    Check(c.Right-c.Left==Px(520)&&c.Bottom-c.Top==Px(334),"compact canvas retains its intended size");
    Color safeMid=b.GetPixel(ox+Px(260),oy+Px(180));
    Check(safeMid.R==255&&safeMid.G==255&&safeMid.B==255,"dot field clears the transition into controls on pure white canvas");
    Color aboveAction=b.GetPixel(ox+Px(260),oy+Px(256));
    Check(aboveAction.R==255&&aboveAction.G==255&&aboveAction.B==255,"action row has no horizontal separator");
    Rect emblem=Bounds(GetDlgItem(Page(w),60002));int emblemInk=0;
    for(int y=emblem.Top-a.Top+2;y<emblem.Bottom-a.Top-2;y+=2)for(int x=emblem.Left-a.Left+2;x<emblem.Right-a.Left-2;x+=2){Color pxColor=b.GetPixel(x,y);if(pxColor.R<80&&pxColor.G<80&&pxColor.B<80)emblemInk++;}
    Check(emblemInk>20,"pure geometric XwX emblem renders crisp dark strokes");
    int perimeterDots=0;
    for(int y=oy+Px(6);y<oy+Px(36);y+=2)for(int x=ox+Px(6);x<ox+Px(450);x+=2){if(b.GetPixel(x,y).R<240)perimeterDots++;}
    for(int y=oy+Px(40);y<oy+Px(310);y+=2){for(int x=ox+Px(6);x<ox+Px(26);x+=2){if(b.GetPixel(x,y).R<240)perimeterDots++;}for(int x=ox+Px(494);x<ox+Px(514);x+=2){if(b.GetPixel(x,y).R<240)perimeterDots++;}}
    Check(perimeterDots>20,"perimeter halftone dot field renders across window margins");
    Rect primaryRect=Bounds(GetDlgItem(w,1));int btnWidth=primaryRect.Right-primaryRect.Left;
    Check(btnWidth>=Px(140)&&btnWidth<=Px(220),"primary button uses compact centered geometry instead of full-width bar");
    int btnMid=(primaryRect.Left+primaryRect.Right)/2,winMid=(c.Left+c.Right)/2;
    Check(Math.Abs(btnMid-winMid)<=Px(2),"primary button stays horizontally centered");
   }
   if(dpi==96){
    SetTheme(w,2);
    using(var b=Capture(w,Path.Combine(directory,"install-dark.png"))){
     Rect a=Bounds(w),c=Client(w);int ox=c.Left-a.Left,oy=c.Top-a.Top;
     Color bg=b.GetPixel(ox+Px(260),oy+Px(180));
     Check(bg.R==31&&bg.G==31&&bg.B==31,"dark theme uses #1F1F1F surface matching main app");
    }
    SetTheme(w,1);
   }
   if(uninstall){
    IntPtr purge=IntPtr.Zero;bool oldStaticFound=false;
    EnumChildWindows(Page(w),(c,p)=>{string t=Text(c);if(IsWindowVisible(c)&&(t.Contains("卸载 XwX Deck")||t.Contains("数据保留")))oldStaticFound=true;if(IsWindowVisible(c)&&(GetWindowLong(c,-16)&15)==3)purge=c;return true;},IntPtr.Zero);
    Check(!oldStaticFound,"uninstall confirm omits redundant static title and footnote copy");
    Check(purge!=IntPtr.Zero&&Text(purge)=="同时删除配置与数据","uninstall confirm exposes native full-data purge option");
    Check(SendMessage(purge,0xf0,IntPtr.Zero,IntPtr.Zero).ToInt64()==0,"full-data purge option is unchecked by default");
    Check(Text(GetDlgItem(w,1))=="卸载","default uninstall action preserves data");
    SendMessage(purge,0xf5,IntPtr.Zero,IntPtr.Zero);Thread.Sleep(60);
    Check(SendMessage(purge,0xf0,IntPtr.Zero,IntPtr.Zero).ToInt64()==1,"clicking purge checkbox checks it");
    Check(Text(GetDlgItem(w,1))=="卸载并删除全部","checking purge updates primary action text to explicit destructive label");
    using(var b=Capture(w,Path.Combine(directory,"uninstall-purge.png"))){
     Rect a=Bounds(w),okR=Bounds(GetDlgItem(w,1));
     Color fill=b.GetPixel((okR.Left+okR.Right)/2-a.Left,okR.Top-a.Top+Px(5));
     Check(fill.R>150&&fill.G<90&&fill.B<80,"checking purge turns primary uninstall button danger red");
    }
    if(dpi==96){SetTheme(w,2);using(var b=Capture(w,Path.Combine(directory,"uninstall-purge-dark.png"))){}SetTheme(w,1);}
    SendMessage(purge,0x100,new IntPtr(32),IntPtr.Zero);SendMessage(purge,0x101,new IntPtr(32),IntPtr.Zero);Thread.Sleep(60);
    Check(SendMessage(purge,0xf0,IntPtr.Zero,IntPtr.Zero).ToInt64()==0,"Space toggles purge checkbox back off");
    Check(Text(GetDlgItem(w,1))=="卸载","unchecking purge restores normal uninstall action label");
   }else{
    bool pathLabelFound=false;IntPtr browseBtn=IntPtr.Zero;
    EnumChildWindows(Page(w),(c,p)=>{if(IsWindowVisible(c)&&Text(c)=="安装位置")pathLabelFound=true;if(IsWindowVisible(c)&&Text(c)=="更改")browseBtn=c;return true;},IntPtr.Zero);
    Check(!pathLabelFound,"install ready omits redundant path heading label");
    Check(browseBtn!=IntPtr.Zero,"install ready exposes inline browse trigger labeled 更改");
   }
   IntPtr closeButton=GetDlgItem(w,60001);Rect closeRect=Bounds(closeButton),windowRect=Bounds(w);
   SetProp(closeButton,"hover",new IntPtr(1));InvalidateRect(closeButton,IntPtr.Zero,false);UpdateWindow(closeButton);Thread.Sleep(40);
   using(var b=Capture(w,Path.Combine(directory,"close-hover.png"))){Color color=b.GetPixel(closeRect.Left-windowRect.Left+Px(4),closeRect.Top-windowRect.Top+Px(4));Check(color.R==196&&color.G==43&&color.B==28,"close hover uses the Windows red backplate");}
   SendMessage(closeButton,0xf3,new IntPtr(1),IntPtr.Zero);InvalidateRect(closeButton,IntPtr.Zero,false);UpdateWindow(closeButton);Thread.Sleep(40);
   using(var b=Capture(w,Path.Combine(directory,"close-pressed.png"))){Color color=b.GetPixel(closeRect.Left-windowRect.Left+Px(4),closeRect.Top-windowRect.Top+Px(4));Check(color.R==168&&color.G==36&&color.B==24,"close press has a distinct darker backplate");}
   SendMessage(closeButton,0xf3,IntPtr.Zero,IntPtr.Zero);SendMessage(closeButton,0x2a3,IntPtr.Zero,IntPtr.Zero);InvalidateRect(closeButton,IntPtr.Zero,false);UpdateWindow(closeButton);
   IntPtr error=IntPtr.Zero;EnumChildWindows(Page(w),(c,p)=>{if(GetProp(c,"error")!=IntPtr.Zero)error=c;return true;},IntPtr.Zero);
   Check(error!=IntPtr.Zero,"page retains its existing inline error control");
   SetWindowText(error,"无法写入所选目录。请检查目录权限，或选择其他位置后重试。原有程序、配置和数据保留。");ShowWindow(error,5);
   Wait(()=>Bounds(error).Bottom<=Bounds(GetDlgItem(w,1)).Top,"error layout settles before the next action");
   Thread.Sleep(60);
   using(var b=Capture(w,Path.Combine(directory,"error.png"))){
    Rect a=Bounds(w),er=Bounds(error);int errInk=0;
    for(int y=er.Top-a.Top;y<er.Bottom-a.Top;y++)for(int x=er.Left-a.Left;x<er.Right-a.Left;x++){Color c=b.GetPixel(x,y);if(c.R>140&&c.G<100&&c.B<100)errInk++;}
    Check(errInk>20,"inline error text renders visibly in danger red");
   }
   Rect e=Bounds(error),action=Bounds(GetDlgItem(w,1)),client=Client(w);
   Check(e.Left>=client.Left&&e.Right<=client.Right&&e.Bottom<=action.Top,"error remains above actions and within the window");ShowWindow(error,0);
   Wait(()=>Client(w).Bottom-Client(w).Top==Px(334),"hidden error releases its reserved space");
   SetProp(w,"smallWork",new IntPtr(1));SendMessage(w,0x1a,IntPtr.Zero,IntPtr.Zero);
   Rect small=Client(w);Check(small.Right-small.Left<=640&&small.Bottom-small.Top<=480,"small work area keeps the whole installer visible");
   ShowWindow(error,5);Wait(()=>Bounds(error).Bottom<=Bounds(GetDlgItem(w,1)).Top,"small-screen error stays above the action");
   small=Client(w);Check(small.Bottom-small.Top<=480,"error space contracts the artwork on a small screen");
   using(var b=Capture(w,Path.Combine(directory,"small-error.png"))){}
   ShowWindow(error,0);RemoveProp(w,"smallWork");SendMessage(w,0x1a,IntPtr.Zero,IntPtr.Zero);Wait(()=>Client(w).Bottom-Client(w).Top==Px(334),"normal work area restores the compact layout");
   int originalDpi=scale;scale=originalDpi==192?96:192;SendMessage(w,0x8000+100,new IntPtr(scale),IntPtr.Zero);Layout(w);
   Check(Client(w).Right-Client(w).Left==Px(520),"DPI change rebuilds geometry on the same window");scale=originalDpi;SendMessage(w,0x8000+100,new IntPtr(scale),IntPtr.Zero);Layout(w);
   IntPtr edit=IntPtr.Zero;EnumChildWindows(Page(w),(c,p)=>{var name=new System.Text.StringBuilder(64);GetClassName(c,name,64);if(name.ToString()=="Edit")edit=c;return true;},IntPtr.Zero);
   if(!uninstall){Check(edit!=IntPtr.Zero,"installation path remains a native editable field");SendMessage(edit,0x100,new IntPtr(13),IntPtr.Zero);}
   else SendMessage(GetDlgItem(w,1),0xf5,IntPtr.Zero,IntPtr.Zero);
   Wait(()=>{IntPtr bar=GetDlgItem(Page(w),1004);return bar!=IntPtr.Zero&&IsWindowVisible(bar);},"progress page did not render");
   Check(!CloseEnabled(w),"close is disabled while installation progresses");
   Thread.Sleep(120);
   IntPtr realBar=GetDlgItem(Page(w),1004);SendMessage(realBar,0x406,IntPtr.Zero,new IntPtr(1000));SendMessage(realBar,0x402,new IntPtr(420),IntPtr.Zero);
   Thread.Sleep(60);
   IntPtr pctLabel=GetDlgItem(Page(w),60005);
   Check(Text(GetDlgItem(Page(w),60004))==(uninstall?"卸载中":"安装中"),"progress status label matches install or uninstall mode");
   Check(Text(pctLabel)=="42%","percentage follows the real NSIS progress range");
   bool progressClean=true;EnumChildWindows(Page(w),(c,p)=>{int id=GetDlgCtrlID(c);if(IsWindowVisible(c)&&id!=60002&&id!=60004&&id!=60005&&id!=1004)progressClean=false;return true;},IntPtr.Zero);Check(progressClean,"progress has one status and no extraction-stage labels");
   using(var b=Capture(w,Path.Combine(directory,"progress.png"))){
    Rect a=Bounds(w),pr=Bounds(pctLabel),barR=Bounds(realBar);
    int leftInk=0,rightInk=0,mid=(pr.Left+pr.Right)/2;
    for(int y=pr.Top-a.Top;y<pr.Bottom-a.Top;y++){
     for(int x=pr.Left-a.Left;x<mid-a.Left;x++){if(b.GetPixel(x,y).R<180)leftInk++;}
     for(int x=mid-a.Left;x<pr.Right-a.Left;x++){if(b.GetPixel(x,y).R<180)rightInk++;}
    }
    Check(rightInk>leftInk&&rightInk>8,"progress percentage renders strictly right-aligned");
    int barMidY=(barR.Top+barR.Bottom)/2-a.Top;int leftDark=0,rightDark=0;
    for(int x=barR.Left-a.Left;x<barR.Left-a.Left+(barR.Right-barR.Left)/3;x++){if(b.GetPixel(x,barMidY).R<90)leftDark++;}
    for(int x=barR.Left-a.Left+(barR.Right-barR.Left)*2/3;x<barR.Right-a.Left;x++){if(b.GetPixel(x,barMidY).R<90)rightDark++;}
    Check(leftDark>0&&rightDark==0,"dot-matrix rail lights reached dots darker than unreached dots");
    int topBorderDark=0;for(int x=barR.Left-a.Left+Px(4);x<barR.Right-a.Left-Px(4);x++){if(b.GetPixel(x,barR.Top-a.Top).R<240)topBorderDark++;}
    Check(topBorderDark==0,"dot-matrix rail has no legacy Win32 sunken border");
   }
   if(dpi==96&&!failure){SetTheme(w,2);using(var b=Capture(w,Path.Combine(directory,"progress-dark.png"))){}SetTheme(w,1);}
   Check(!IsWindowVisible(GetDlgItem(w,1))&&!IsWindowVisible(GetDlgItem(w,2)),"installation progress hides both bottom actions");
   Wait(()=>CloseEnabled(w)&&Page(w)!=IntPtr.Zero,"finish page did not render");Thread.Sleep(100);Layout(w);Drag(w);
   if(failure){
    IntPtr failMsg=GetDlgItem(Page(w),60006),logCtl=GetDlgItem(Page(w),60007),copyBtn=GetDlgItem(Page(w),60008),closeAction=GetDlgItem(w,2);
    using(var b=Capture(w,Path.Combine(directory,"failure.png"))){
     Rect a=Bounds(w),cr=Bounds(closeAction);int bright=0;
     for(int x=cr.Left-a.Left+Px(8);x<cr.Right-a.Left-Px(8);x++){Color color=b.GetPixel(x,cr.Top-a.Top+Px(3));if(color.R>210&&color.G>210&&color.B>210)bright++;}
     Check(bright==0,"failure close button has no white focus stripe");
    }
    SetTheme(w,2);using(var b=Capture(w,Path.Combine(directory,"failure-dark.png"))){}SetTheme(w,1);
    Check(IsWindowVisible(closeAction)&&IsWindowEnabled(closeButton),"failure restores a usable close action");
    Check(!IsWindowVisible(GetDlgItem(Page(w),60005)),"failure keeps previous progress percentage hidden");
    Check(Text(failMsg).Contains("未完成"),"failure renders concise error summary");
    Check(logCtl!=IntPtr.Zero&&Text(logCtl).EndsWith(".log"),"failure separates log path into dedicated mono bar");
    Check(copyBtn!=IntPtr.Zero&&Text(copyBtn)=="复制","failure provides inline copy button for log path");
    SendMessage(copyBtn,0xf5,IntPtr.Zero,IntPtr.Zero);Thread.Sleep(60);
    Check(Text(copyBtn)=="已复制","clicking failure copy button confirms copied state");
    SendMessage(closeButton,0xf5,IntPtr.Zero,IntPtr.Zero);Check(process.WaitForExit(5000),"failed setup exits through close");
    File.WriteAllLines(Path.Combine(directory,"checks.txt"),checks);Console.WriteLine("PASS "+checks.Count+" failure presentation checks");return;
   }
   IntPtr next=GetDlgItem(w,1);SendMessage(next,0xf4,new IntPtr(1),new IntPtr(1));
   Check((GetWindowLong(next,-16)&15)==11,"default-button changes retain owner drawing");
   SendMessage(w,0x127,new IntPtr((1<<16)|1),IntPtr.Zero);
   using(var bitmap=Capture(w,Path.Combine(directory,"finish.png"))){
    Rect a=Bounds(w),b=Bounds(next);int bright=0;for(int x=b.Left-a.Left+Px(8);x<b.Right-a.Left-Px(8);x++){Color color=bitmap.GetPixel(x,b.Top-a.Top+Px(3));if(color.R>210&&color.G>210&&color.B>210)bright++;}
    Check(bright==0,"primary button has no white focus stripe");
   }
   if(dpi==96){SetTheme(w,2);using(var b=Capture(w,Path.Combine(directory,"finish-dark.png"))){}SetTheme(w,1);}
   SendMessage(w,0x127,new IntPtr((1<<16)|2),IntPtr.Zero);using(var b=Capture(w,Path.Combine(directory,"keyboard-focus.png"))){}
   Check(GetDlgItem(Page(w),60003)==IntPtr.Zero,"version and repeated completion label stay removed");
   Check(Text(next)=="完成","finish primary action respects the selected options");
   var options=new List<IntPtr>();EnumChildWindows(Page(w),(c,p)=>{if(IsWindowVisible(c)&&(GetWindowLong(c,-16)&15)==3)options.Add(c);return true;},IntPtr.Zero);
   Check(options.Count==(uninstall?0:2),"installation finish exposes exactly two native checkboxes");
   if(!uninstall){
    Check(Text(options[0])=="添加桌面快捷方式"&&Text(options[1])=="立即打开 XwX Deck","finish labels describe the independent actions");
    foreach(var option in options){Check(SendMessage(option,0xf0,IntPtr.Zero,IntPtr.Zero).ToInt64()==1,"finish option is checked by default");Check(Bounds(option).Bottom<Bounds(next).Top,"finish option stays above the completion action");}
    Check(Bounds(options[0]).Top==Bounds(options[1]).Top&&Bounds(options[0]).Bottom==Bounds(options[1]).Bottom,"finish options align on one horizontal row");
    Check(Bounds(options[0]).Right<Bounds(options[1]).Left,"finish options retain a horizontal gap");
    SendMessage(options[0],0xf5,IntPtr.Zero,IntPtr.Zero);Check(SendMessage(options[0],0xf0,IntPtr.Zero,IntPtr.Zero).ToInt64()==0,"styled checkbox retains native click behavior");
    SendMessage(options[0],0x100,new IntPtr(32),IntPtr.Zero);SendMessage(options[0],0x101,new IntPtr(32),IntPtr.Zero);Check(SendMessage(options[0],0xf0,IntPtr.Zero,IntPtr.Zero).ToInt64()==1,"styled checkbox retains native Space behavior");
   }
   SendMessage(closeButton,0xf5,IntPtr.Zero,IntPtr.Zero);Check(process.WaitForExit(5000),"finish close button exits the owned fixture");
   Check(!File.Exists(Path.Combine(Path.GetDirectoryName(executable),"launch-clicked.txt")),"closing finish does not request application startup");
   process.Dispose();process=Process.Start(new ProcessStartInfo(executable){UseShellExecute=false});w=IntPtr.Zero;
   Wait(()=>{EnumWindows((c,p)=>{uint pid;GetWindowThreadProcessId(c,out pid);if(pid==process.Id&&IsWindowVisible(c))w=c;return true;},IntPtr.Zero);return w!=IntPtr.Zero&&Page(w)!=IntPtr.Zero;},"second fixture did not render");
   SendMessage(w,0x112,new IntPtr(0xf060),IntPtr.Zero);Check(process.WaitForExit(5000),"native close exits before installation without starting a task");
   if(!uninstall)for(int combination=0;combination<4;combination++){
    string launch=Path.Combine(Path.GetDirectoryName(executable),"launch-clicked.txt"),shortcut=Path.Combine(Path.GetDirectoryName(executable),"shortcut-clicked.txt");File.Delete(launch);File.Delete(shortcut);
    process.Dispose();process=Process.Start(new ProcessStartInfo(executable){UseShellExecute=false});w=IntPtr.Zero;
    Wait(()=>{EnumWindows((c,p)=>{uint pid;GetWindowThreadProcessId(c,out pid);if(pid==process.Id&&IsWindowVisible(c))w=c;return true;},IntPtr.Zero);return w!=IntPtr.Zero&&Page(w)!=IntPtr.Zero;},"option fixture did not render");
    SendMessage(GetDlgItem(w,1),0xf5,IntPtr.Zero,IntPtr.Zero);
    Wait(()=>GetDlgItem(Page(w),1004)!=IntPtr.Zero,"option fixture reaches progress");Wait(()=>CloseEnabled(w)&&Text(GetDlgItem(w,1))=="完成","option fixture reaches finish");
    options.Clear();EnumChildWindows(Page(w),(c,p)=>{if(IsWindowVisible(c)&&(GetWindowLong(c,-16)&15)==3)options.Add(c);return true;},IntPtr.Zero);
    Check(options.Count==2,"repeat installation retains the two options");
    for(int i=0;i<2;i++)SendMessage(options[i],0xf1,new IntPtr((combination>>i)&1),IntPtr.Zero);
    SendMessage(GetDlgItem(w,1),0xf5,IntPtr.Zero,IntPtr.Zero);Check(process.WaitForExit(5000),"selected finish completes");
    Check(File.Exists(shortcut)==((combination&1)!=0)&&File.Exists(launch)==((combination&2)!=0),"each checkbox combination executes only its selected actions");
   }
   File.WriteAllLines(Path.Combine(directory,"checks.txt"),checks);Console.WriteLine("PASS "+checks.Count+" presentation checks at "+dpi+" logical DPI");
  }finally{if(!process.HasExited)process.Kill();process.Dispose();}
 }
}
'@
[SetupPresentation]::Run($env:XWX_SETUP_UI_BINARY,$env:XWX_SETUP_UI_OUTPUT,[int]$env:XWX_SETUP_UI_DPI,($env:XWX_SETUP_UI_SCENARIO -eq 'uninstall'),($env:XWX_SETUP_UI_SCENARIO -eq 'failure'),($env:XWX_SETUP_UI_SCENARIO -eq 'running'))
`;
await writeFile(join(work,'presentation.ps1'),'\ufeff'+harness);
const results=[];
const selectedScenario=process.argv.find(value=>value.startsWith('--scenario='))?.slice(11);
if(selectedScenario)assert.ok(['install','uninstall','failure','running'].includes(selectedScenario));
for(const scenario of (selectedScenario?[selectedScenario]:['install','uninstall','failure','running']))for(const dpi of (scenario==='failure'?[96]:[96,120,144,192])){
 const fixture=join(work,scenario,String(dpi));await mkdir(join(fixture,'tools/native'),{recursive:true});await mkdir(join(fixture,'assets'));
 let pages=preview;
 if(scenario==='failure')pages=pages.replace('Sleep 1800','Sleep 1800\n  Call ShowInstallFailure\n  Abort "presentation failure"');
 if(scenario==='running'){
  const closeScript=join(fixture,'mock-close.mjs');
  const errFile=join(fixture,'mock-error.txt');
  const failFlag=join(fixture,'fail-once.flag');
  await writeFile(closeScript,
    `import {existsSync,writeFileSync} from 'node:fs';\n`+
    `await new Promise(r=>setTimeout(r,600));\n`+
    `if(existsSync(${JSON.stringify(failFlag)})){\n`+
    `  writeFileSync(${JSON.stringify(errFile)},Buffer.from('无法关闭旧版，请先从托盘退出后重试','utf16le'));\n`+
    `  process.exit(1);\n`+
    `}\n`+
    `process.exit(0);\n`);
  pages=replaceOnce(pages,/Function InstallLeave\r?\nFunctionEnd/,
    'Function InstallLeave\n' +
    '  StrCpy $2 "检测到旧版 XwX Deck 1.3.7 正在运行，$\\n继续安装将立即关闭旧版，是否确认？"\n' +
    `  StrCpy $3 '"${process.execPath}" "${closeScript}"'\n` +
    `  StrCpy $4 "${errFile}"\n` +
    "  System::Call /NOUNLOAD '$PLUGINSDIR\\XwXSetupSkin.dll::ConfirmCloseRunning(p $HWNDPARENT, w r2, w r3, w r4) i .r1'\n" +
    '  ${If} $1 != 1\n' +
    '    Abort\n' +
    '  ${EndIf}\n' +
    'FunctionEnd');
 }
 if(scenario==='uninstall'){
  pages=pages.replace('Caption "XwX Deck 安装程序"','Caption "XwX Deck 卸载程序"').replace('DetailPrint "正在安装 XwX Deck…"','DetailPrint "正在卸载 XwX Deck…"');
  for(const [target,source] of [['InstallPage','un.ConfirmPage'],['InstallProgress','un.Progress'],['FinishPage','un.FinishPage']]){
   const body=template.match(new RegExp('Function '+source.replaceAll('.','\\.')+'\\r?\\n[\\s\\S]*?FunctionEnd'))?.[0];assert.ok(body);
   pages=replaceOnce(pages,new RegExp('Function '+target+'\\r?\\n[\\s\\S]*?FunctionEnd'),body.replace('Function '+source,'Function '+target));
  }
 }
 await writeFile(join(fixture,'tools/native/windows-setup.nsi'),pages);
 let fixtureSkin=replaceOnce(skin,/dpi = GetDpiForWindow\(parent\)/,'dpi = '+dpi);
 fixtureSkin=replaceOnce(fixtureSkin,/RECT work = monitor\.rcWork, current;/,'RECT work = monitor.rcWork, current; if (GetProp(mainWindow, L"smallWork")) work = {0, 0, 640, 480};');
 fixtureSkin=replaceOnce(fixtureSkin,/if \(msg == WM_DPICHANGED\)/,'if (msg == WM_APP + 100) { RECT suggested; GetWindowRect(window, &suggested); SendMessage(window, WM_DPICHANGED, MAKELONG(wp, wp), (LPARAM)&suggested); return 0; }\n    if (msg == WM_DPICHANGED)');
 await writeFile(join(fixture,'tools/native/windows-setup-skin.cpp'),fixtureSkin);
 await copyFile(join(root,'assets/icon.ico'),join(fixture,'assets/icon.ico'));
 const artifact=await buildWindowsSetup({root:fixture,binary,output:join(fixture,'presentation.exe'),version,includeOptionalWorker:false});
 const result=spawnSync(join(process.env.WINDIR,'System32/WindowsPowerShell/v1.0/powershell.exe'),['-NoProfile','-NonInteractive','-File',join(work,'presentation.ps1')],{env:{...process.env,XWX_SETUP_UI_BINARY:artifact.path,XWX_SETUP_UI_OUTPUT:fixture,XWX_SETUP_UI_DPI:String(dpi),XWX_SETUP_UI_SCENARIO:scenario},windowsHide:true,encoding:'utf8',timeout:60000});
 await writeFile(join(fixture,'test.log'),result.stdout+result.stderr);assert.ifError(result.error);assert.equal(result.status,0,result.stdout+result.stderr);
 results.push({scenario,dpi,checks:(await readFile(join(fixture,'checks.txt'),'utf8')).trim().split(/\r?\n/),directory:fixture});console.log(scenario+': '+result.stdout.trim());
}
await writeFile(join(work,'summary.json'),JSON.stringify({passed:true,results,scope:'Actual NSIS pages with program, launch and registration operations removed; injected logical scales and theme overrides, not physical Windows display changes'},null,2)+'\n');
console.log(work);
