// Installer presentation only. NSIS owns installation, navigation and transactions.
// No application backend or additional desktop runtime is embedded here.
#define UNICODE
#define _UNICODE
#define NOMINMAX
#include <windows.h>
#include <windowsx.h>
#include <commctrl.h>
#include <uxtheme.h>
#include <dwmapi.h>
#include <gdiplus.h>
#include <shobjidl.h>
#include <shlobj.h>
#include <cmath>
#include <cstdint>
#include <algorithm>
#include <process.h>
using namespace Gdiplus;
static HWND mainWindow;
static HWND activePage;
static HWND pathField;
static int dpi = 96, fontDpi;
static HBRUSH white;
static HFONT regular, titleFont, mono, closeFont;
static HANDLE wordmarkResource;
static bool hasWordmark, fallbackBorder, layingOut;
static int pageMode, W=520, H=334, artHeight=190, gutter=32, errorHeight=34, reservedExtra;
static double fieldTime=83;
static ULONGLONG lastFrame;
static HINSTANCE skinModule;
BOOL WINAPI DllMain(HINSTANCE module,DWORD reason,LPVOID) {if(reason==DLL_PROCESS_ATTACH)skinModule=module;return TRUE;}
static HBITMAP field;
static ULONG_PTR graphicsToken;
// All sizes are logical pixels. The current monitor supplies scale and available space.
static const int TITLE=32;
static int px(int n);
extern "C" void __stdcall Skin(HWND parent,HWND page,const wchar_t* message,int mode);
static ULONGLONG folderStarted;
static int folderOpenMs=-1;
static void CALLBACK folderShown(HWINEVENTHOOK,DWORD,HWND window,LONG object,LONG,DWORD,DWORD) {
  wchar_t name[32];
  if(folderOpenMs<0&&object==OBJID_WINDOW&&GetClassName(window,name,32)&&wcscmp(name,L"#32770")==0)
    folderOpenMs=int(GetTickCount64()-folderStarted);
}
struct FolderRequest { HWND owner;const wchar_t* initial;wchar_t* output;int capacity;int result=-1; };
// A dedicated STA keeps slow shell extensions and unavailable paths off the installer UI thread.
static unsigned __stdcall chooseFolder(void* context) {
  auto& request=*static_cast<FolderRequest*>(context);
  SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(request.owner));
  HRESULT init=CoInitializeEx(nullptr,COINIT_APARTMENTTHREADED);
  if(FAILED(init))return 0;
  IFileOpenDialog* dialog=nullptr;
  HRESULT result=CoCreateInstance(CLSID_FileOpenDialog,nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&dialog));
  if(SUCCEEDED(result)) {
    DWORD options=0;dialog->GetOptions(&options);
    dialog->SetOptions(options|FOS_PICKFOLDERS|FOS_FORCEFILESYSTEM|FOS_DONTADDTORECENT|FOS_NOCHANGEDIR);
    // Keep this picker's saved shell state separate from other applications' remote/recent folders.
    const GUID client={0xb8bb170a,0x5604,0x4a87,{0x9f,0x55,0x1e,0x53,0xaf,0x80,0xc3,0x91}};
    dialog->SetClientGuid(client);
    dialog->SetTitle(L"选择安装位置");
    IShellItem* start=nullptr;
    wchar_t folder[32768]={};
    if(request.initial&&wcslen(request.initial)<32768)wcscpy_s(folder,request.initial);
    wchar_t root[4]={folder[0],L':',L'\\',0};
    // Probing an offline UNC or mapped drive can block for Windows' network timeout.
    if(folder[1]!=L':'||GetDriveType(root)!=DRIVE_FIXED)folder[0]=0;
    // A first install's final folder does not exist yet. Start at its nearest
    // existing parent instead of loading the user's potentially remote Home view.
    while(folder[0]) {
      DWORD attributes=GetFileAttributes(folder);
      if(attributes!=INVALID_FILE_ATTRIBUTES&&(attributes&FILE_ATTRIBUTE_DIRECTORY))break;
      wchar_t* slash=wcsrchr(folder,L'\\');if(!slash)slash=wcsrchr(folder,L'/');
      if(!slash){folder[0]=0;break;}if(slash==folder+2&&folder[1]==L':'){slash[1]=0;break;}*slash=0;
    }
    if(!folder[0]){GetWindowsDirectory(folder,32768);folder[3]=0;}
    if(SUCCEEDED(SHCreateItemFromParsingName(folder,nullptr,IID_PPV_ARGS(&start)))){dialog->SetFolder(start);start->Release();}
    auto hook=SetWinEventHook(EVENT_OBJECT_SHOW,EVENT_OBJECT_SHOW,nullptr,folderShown,GetCurrentProcessId(),GetCurrentThreadId(),WINEVENT_OUTOFCONTEXT);
    result=dialog->Show(request.owner);
    if(hook)UnhookWinEvent(hook);
    if(SUCCEEDED(result)) {
      IShellItem* item=nullptr;
      result=dialog->GetResult(&item);
      if(SUCCEEDED(result)) {
        PWSTR path=nullptr;result=item->GetDisplayName(SIGDN_FILESYSPATH,&path);
        if(SUCCEEDED(result)){if(wcslen(path)<size_t(request.capacity))wcscpy_s(request.output,request.capacity,path);else result=E_INVALIDARG;CoTaskMemFree(path);}
        item->Release();
      }
    }
    dialog->Release();
  }
  CoUninitialize();
  request.result=SUCCEEDED(result)?1:result==HRESULT_FROM_WIN32(ERROR_CANCELLED)?0:-1;
  return 0;
}
// Use the same modern shell dialog family as the application's image picker.
extern "C" int __stdcall ChooseFolder(HWND owner,const wchar_t* initial,wchar_t* output,int capacity) {
  if(!output||capacity<1)return -1;
  output[0]=0;folderOpenMs=-1;folderStarted=GetTickCount64();
  FolderRequest request{owner,initial,output,capacity};
  bool enabled=owner&&IsWindowEnabled(owner);
  if(enabled)EnableWindow(owner,FALSE);
  HANDLE thread=reinterpret_cast<HANDLE>(_beginthreadex(nullptr,0,chooseFolder,&request,0,nullptr));
  if(thread){
    MSG message;bool quit=false;int quitCode=0;
    while(MsgWaitForMultipleObjects(1,&thread,FALSE,INFINITE,QS_ALLINPUT)!=WAIT_OBJECT_0){
      while(PeekMessage(&message,nullptr,0,0,PM_REMOVE)){
        if(message.message==WM_QUIT){quit=true;quitCode=int(message.wParam);}
        else{TranslateMessage(&message);DispatchMessage(&message);}
      }
    }
    CloseHandle(thread);
    if(quit)PostQuitMessage(quitCode);
  }
  if(enabled){EnableWindow(owner,TRUE);SetForegroundWindow(owner);}
  return request.result;
}
extern "C" int __stdcall FolderOpenMilliseconds() {
  return folderOpenMs;
}
static int px(int n) { return MulDiv(n,dpi,96); }
static bool progressing() { return pageMode==2||pageMode==5; }
static double smooth(double a,double b,double v) { double x=std::clamp((v-a)/(b-a),0.,1.);return x*x*(3-2*x); }
static double mix(double a,double b,double t) { return a+(b-a)*t; }
static double hash(int x,int y) { uint32_t n=uint32_t(x)*374761393u+uint32_t(y)*668265263u;n=(n^(n>>13))*1274126177u;return double(n^(n>>16))/4294967295.; }
static double noise(double x,double y) { int ix=int(floor(x)),iy=int(floor(y));double fx=x-ix,fy=y-iy,ux=fx*fx*(3-2*fx),uy=fy*fy*(3-2*fy);return mix(mix(hash(ix,iy),hash(ix+1,iy),ux),mix(hash(ix,iy+1),hash(ix+1,iy+1),ux),uy); }
static double fbm(double x,double y) { double v=0,w=.5,total=0;for(int i=0;i<4;i++){v+=noise(x,y)*w;total+=w;x=x*2.03+17.1;y=y*2.03+9.2;w*=.5;}return v/total; }
static void move(HWND control,int x,int y,int w,int h) { if(control)SetWindowPos(control,nullptr,px(x),px(y),px(w),px(h),SWP_NOZORDER|SWP_NOACTIVATE); }
static void makeField() {
  Bitmap bitmap(px(W),px(H),PixelFormat32bppARGB);Graphics g(&bitmap);g.Clear(Color(252,252,251));
  g.SetSmoothingMode(SmoothingModeAntiAlias);g.ScaleTransform(float(dpi)/96,float(dpi)/96);
  // Trace's fixed grid, four-octave noise and dot-size modulation, including its drift.
  const double step=6,t=fieldTime*.4,flow=.42,dx=t*flow*3,dy=t*flow*.9;
  for(double y=-step;y<artHeight+step;y+=step)for(double x=-step;x<W+step;x+=step){
    double gx=x/step+dx,gy=y/step+dy;
    double wx=fbm(gx*.038+t*.22,gy*.038+4.1)-.5,wy=fbm(gx*.038+8.2,gy*.038-t*.17)-.5;
    double n1=fbm(gx*.058+wx*.92+t*.52,gy*.058+wy*.92+t*.13),n2=fbm(gx*.030-t*.10,gy*.030+t*.18),fine=fbm(gx*.115-t*.14,gy*.115+t*.10);
    double value=std::clamp(((n1*.76+n2*.18-.008)-.5)*1.04+.5,0.,1.);
    double speckles=smooth(.50,.82,fine)*.12*(1-smooth(.42,.82,value));
    double growth=pow(smooth(.31,.81,std::min(1.,value+speckles)),1.08);
    double r=.7*step*(.028+growth*.338);
    double safe=hypot((x-W/2.)/125,(y-artHeight*.54)/39);
    double alpha=.78*smooth(.8,1.8,safe)*(1-smooth(artHeight-32,artHeight,y));
    if(r<=.05||alpha<.004)continue;
    SolidBrush dot(Color(BYTE(round(255*alpha)),11,12,11));g.FillEllipse(&dot,REAL(x-r),REAL(y-r),REAL(r*2),REAL(r*2));
  }
  HBITMAP next=nullptr;bitmap.GetHBITMAP(Color::White,&next);
  if(next){if(field)DeleteObject(field);field=next;}
  if(fallbackBorder&&field){HDC dc=CreateCompatibleDC(nullptr);auto old=SelectObject(dc,field);RECT all={0,0,px(W),px(H)};HBRUSH edge=CreateSolidBrush(RGB(213,214,210));FrameRect(dc,&all,edge);DeleteObject(edge);SelectObject(dc,old);DeleteDC(dc);}
}
static void roundRect(HDC dc,RECT r,int radius,Color fill,Color edge);
static void paintField(HWND window,HDC dc) {
  RECT r;GetClientRect(window,&r);FillRect(dc,&r,white);if(!field)return;
  POINT p={0,0};MapWindowPoints(window,mainWindow,&p,1);
  HDC memory=CreateCompatibleDC(dc);auto old=SelectObject(memory,field);BitBlt(dc,0,0,r.right,r.bottom,memory,p.x,p.y,SRCCOPY);SelectObject(memory,old);DeleteDC(memory);
  if(window==activePage&&pageMode==0)roundRect(dc,{px(gutter),px(artHeight+30),px(W-gutter-76),px(artHeight+64)},px(6),Color(252,252,251),GetFocus()==pathField?Color(125,129,134):Color(220,222,219));
}
static void roundRect(HDC dc,RECT r,int radius,Color fill,Color edge) {
  Graphics g(dc);g.SetSmoothingMode(SmoothingModeAntiAlias);GraphicsPath path;
  REAL x=REAL(r.left)+.5f,y=REAL(r.top)+.5f,w=REAL(r.right-r.left)-1,h=REAL(r.bottom-r.top)-1,d=REAL(radius*2);
  path.AddArc(x,y,d,d,180,90);path.AddArc(x+w-d,y,d,d,270,90);path.AddArc(x+w-d,y+h-d,d,d,0,90);path.AddArc(x,y+h-d,d,d,90,90);path.CloseFigure();
  SolidBrush brush(fill);g.FillPath(&brush,&path);if(edge.GetA()){Pen pen(edge,1);g.DrawPath(&pen,&path);}
}
static void makeFonts() {
  HFONT old[]={regular,titleFont,mono,closeFont};
  regular=CreateFont(-px(12),0,0,0,FW_NORMAL,FALSE,FALSE,FALSE,DEFAULT_CHARSET,OUT_DEFAULT_PRECIS,CLIP_DEFAULT_PRECIS,CLEARTYPE_QUALITY,DEFAULT_PITCH,L"Microsoft YaHei UI");
  titleFont=CreateFont(-px(artHeight<150?29:34),0,0,0,FW_MEDIUM,FALSE,FALSE,FALSE,DEFAULT_CHARSET,OUT_DEFAULT_PRECIS,CLIP_DEFAULT_PRECIS,CLEARTYPE_QUALITY,DEFAULT_PITCH,hasWordmark?L"Urbanist":L"Segoe UI");
  mono=CreateFont(-px(12),0,0,0,FW_NORMAL,FALSE,FALSE,FALSE,DEFAULT_CHARSET,OUT_DEFAULT_PRECIS,CLIP_DEFAULT_PRECIS,CLEARTYPE_QUALITY,FIXED_PITCH,L"Consolas");
  closeFont=CreateFont(-px(10),0,0,0,FW_NORMAL,FALSE,FALSE,FALSE,DEFAULT_CHARSET,OUT_DEFAULT_PRECIS,CLIP_DEFAULT_PRECIS,CLEARTYPE_QUALITY,DEFAULT_PITCH,L"Segoe MDL2 Assets");
  EnumChildWindows(mainWindow,[](HWND child,LPARAM)->BOOL{int id=GetDlgCtrlID(child);HFONT font=id==60002?titleFont:id==60005||child==pathField?mono:regular;SendMessage(child,WM_SETFONT,(WPARAM)font,FALSE);return TRUE;},0);
  for(auto font:old)if(font)DeleteObject(font);
  fontDpi=dpi;
}
static bool visibleStyle(HWND window) { return window&&(GetWindowLongPtr(window,GWL_STYLE)&WS_VISIBLE); }
static void arrangeField(HWND window,int kind) {
  const int width=W-2*gutter,row=artHeight+30;
  if(kind==0)move(window,gutter+10,row+8,width-96,20);
  if(kind==1)move(window,W-gutter-68,row,68,34);
  if(kind==2)move(window,gutter,artHeight+4,width,18);
  if(kind==3)move(window,gutter,row+42+(pageMode==1?6:0),width,errorHeight);
  if(kind==4)move(window,gutter,artHeight+10,width,24);
  if(kind==6)move(window,gutter,artHeight+40,width,42);
  if(kind==8)move(window,gutter,row+46+errorHeight,width,18);
  if(kind==9||kind==10){
    int sizes[]={144,144};
    EnumChildWindows(activePage,[](HWND child,LPARAM parameter)->BOOL{
      int option=int(INT_PTR(GetProp(child,L"fieldKind")))-10;
      if(option==0||option==1){
        wchar_t text[128];GetWindowText(child,text,128);SIZE size;
        HDC dc=GetDC(child);auto old=SelectObject(dc,regular);GetTextExtentPoint32(dc,text,int(wcslen(text)),&size);SelectObject(dc,old);ReleaseDC(child,dc);
        reinterpret_cast<int*>(parameter)[option]=MulDiv(size.cx,96,dpi)+24;
      }
      return TRUE;
    },reinterpret_cast<LPARAM>(sizes));
    int gap=W<380?16:28;
    if(sizes[0]+sizes[1]+gap>width)sizes[0]=sizes[1]=(width-gap)/2;
    int left=(W-sizes[0]-sizes[1]-gap)/2;
    move(window,left+(kind==10?sizes[0]+gap:0),artHeight+34,kind==9?sizes[0]:sizes[1],32);
  }
  if(kind==11)move(window,gutter,H-110,width,42);
}
static int extraSpace() {
  int extra=0;
  EnumChildWindows(activePage,[](HWND child,LPARAM parameter)->BOOL{
    int kind=int(INT_PTR(GetProp(child,L"fieldKind")))-1;
    if(visibleStyle(child)&&kind==3){
      HDC dc=GetDC(child);auto old=SelectObject(dc,regular);RECT r={0,0,px(W-2*gutter),0};wchar_t text[2048];GetWindowText(child,text,2048);DrawText(dc,text,-1,&r,DT_CALCRECT|DT_WORDBREAK|DT_NOPREFIX);SelectObject(dc,old);ReleaseDC(child,dc);
      errorHeight=std::max(34,MulDiv(r.bottom,96,dpi)+2);*reinterpret_cast<int*>(parameter)=std::max(*reinterpret_cast<int*>(parameter),errorHeight+6);
    }
    if(visibleStyle(child)&&kind==8)*reinterpret_cast<int*>(parameter)+=22;
    if(visibleStyle(child)&&kind==11)*reinterpret_cast<int*>(parameter)+=48;
    return TRUE;
  },reinterpret_cast<LPARAM>(&extra));
  return extra;
}
static void layout(const RECT* suggested=nullptr) {
  if(layingOut)return;layingOut=true;
  MONITORINFO monitor={sizeof(monitor)};GetMonitorInfo(suggested?MonitorFromRect(suggested,MONITOR_DEFAULTTONEAREST):MonitorFromWindow(mainWindow,MONITOR_DEFAULTTONEAREST),&monitor);
  RECT work=monitor.rcWork,current;GetWindowRect(mainWindow,&current);
  W=std::max(240,std::min(520,MulDiv(work.right-work.left,96,dpi)-32));
  int available=MulDiv(work.bottom-work.top,96,dpi)-32;
  gutter=W<380?22:32;if(W<420&&available<320)gutter=20;
  if(fontDpi!=dpi)makeFonts();
  int extra=extraSpace();reservedExtra=extra;
  artHeight=std::max(32,std::min(W<380?155:190,available-144-extra));H=artHeight+144+extra;
  bool firstLayout=!field;
  makeFonts();makeField();
  int left=suggested?suggested->left:firstLayout?(current.left+current.right-px(W))/2:current.left;
  int top=suggested?suggested->top:firstLayout?(current.top+current.bottom-px(H))/2:current.top;
  left=std::max(int(work.left),std::min(left,int(work.right)-px(W)));top=std::max(int(work.top),std::min(top,int(work.bottom)-px(H)));
  SetWindowPos(mainWindow,nullptr,left,top,px(W),px(H),SWP_NOZORDER|SWP_NOACTIVATE);
  move(activePage,0,0,W,H);move(GetDlgItem(mainWindow,60001),W-46,0,46,TITLE);
  move(GetDlgItem(activePage,60002),0,int(artHeight*.54)-20,W,42);
  move(GetDlgItem(mainWindow,IDOK),gutter,H-62,W-2*gutter,38);
  move(GetDlgItem(mainWindow,IDCANCEL),gutter,H-62,W-2*gutter,38);
  EnumChildWindows(activePage,[](HWND child,LPARAM)->BOOL{auto kind=GetProp(child,L"fieldKind");if(kind)arrangeField(child,int(INT_PTR(kind))-1);return TRUE;},0);
  if(progressing()){
    move(GetDlgItem(activePage,60004),gutter,artHeight+44,W-2*gutter-70,20);
    move(GetDlgItem(activePage,60005),W-gutter-64,artHeight+44,64,20);
    move(GetDlgItem(activePage,1004),gutter,artHeight+74,W-2*gutter,3);
  }
  if(pageMode==6)move(GetDlgItem(activePage,60006),gutter,artHeight+16,W-2*gutter,64);
  layingOut=false;RedrawWindow(mainWindow,nullptr,nullptr,RDW_INVALIDATE|RDW_ALLCHILDREN|RDW_ERASE);
}
static LRESULT CALLBACK labelProc(HWND window,UINT msg,WPARAM wp,LPARAM lp,UINT_PTR,DWORD_PTR) {
  if(msg==WM_ERASEBKGND)return 1;
  if((msg==WM_WINDOWPOSCHANGED||msg==WM_SETTEXT)&&GetProp(window,L"fieldKind")&&!layingOut){auto result=DefSubclassProc(window,msg,wp,lp);layout();return result;}
  if(msg==WM_PAINT){PAINTSTRUCT paint;HDC dc=BeginPaint(window,&paint);paintField(window,dc);RECT r;GetClientRect(window,&r);SetBkMode(dc,TRANSPARENT);int id=GetDlgCtrlID(window);SetTextColor(dc,GetProp(window,L"error")?RGB(166,52,41):id==60002?RGB(23,24,26):RGB(100,103,108));
    HFONT font=(HFONT)SendMessage(window,WM_GETFONT,0,0);auto old=SelectObject(dc,font?font:regular);wchar_t text[2048];GetWindowText(window,text,2048);
    DrawText(dc,text,-1,&r,DT_NOPREFIX|(id==60002?DT_CENTER|DT_SINGLELINE|DT_VCENTER:id==60005?DT_RIGHT|DT_SINGLELINE:DT_WORDBREAK));SelectObject(dc,old);EndPaint(window,&paint);return 0;}
  return DefSubclassProc(window,msg,wp,lp);
}
static LRESULT CALLBACK editProc(HWND window,UINT msg,WPARAM wp,LPARAM lp,UINT_PTR,DWORD_PTR) {
  if(msg==WM_GETDLGCODE&&lp&&(((MSG*)lp)->wParam==VK_RETURN||((MSG*)lp)->wParam==VK_ESCAPE))return DLGC_WANTMESSAGE;
  if(msg==WM_KEYDOWN&&wp==VK_RETURN){if(IsWindowEnabled(GetDlgItem(mainWindow,IDOK)))PostMessage(mainWindow,WM_COMMAND,IDOK,0);return 0;}
  if(msg==WM_KEYDOWN&&wp==VK_ESCAPE){PostMessage(mainWindow,WM_COMMAND,IDCANCEL,0);return 0;}
  if(msg==WM_ERASEBKGND)return 1;
  if(msg==WM_SETFOCUS||msg==WM_KILLFOCUS){auto result=DefSubclassProc(window,msg,wp,lp);InvalidateRect(activePage,nullptr,TRUE);return result;}
  return DefSubclassProc(window,msg,wp,lp);
}
static LRESULT CALLBACK checkboxProc(HWND window,UINT msg,WPARAM wp,LPARAM lp,UINT_PTR,DWORD_PTR) {
  if(msg==WM_ERASEBKGND)return 1;
  if(msg==WM_PAINT||msg==WM_PRINTCLIENT){
    PAINTSTRUCT paint;HDC dc=msg==WM_PAINT?BeginPaint(window,&paint):(HDC)wp;
    paintField(window,dc);RECT r;GetClientRect(window,&r);
    bool checked=SendMessage(window,BM_GETCHECK,0,0)==BST_CHECKED;
    RECT box={0,(r.bottom-px(15))/2,px(15),(r.bottom+px(15))/2};
    roundRect(dc,box,px(4),checked?Color(23,24,26):Color(252,252,251),checked?Color(23,24,26):Color(175,178,180));
    if(checked){
      Graphics graphics(dc);graphics.SetSmoothingMode(SmoothingModeAntiAlias);Pen pen(Color(252,252,251),REAL(px(1))+.5f);
      pen.SetStartCap(LineCapRound);pen.SetEndCap(LineCapRound);
      Point points[]={{px(4),box.top+px(8)},{px(6),box.top+px(10)},{px(11),box.top+px(5)}};graphics.DrawLines(&pen,points,3);
    }
    r.left=px(23);wchar_t text[128];GetWindowText(window,text,128);SetBkMode(dc,TRANSPARENT);SetTextColor(dc,RGB(23,24,26));
    auto old=SelectObject(dc,regular);RECT measured=r;DrawText(dc,text,-1,&measured,DT_CALCRECT|DT_WORDBREAK|DT_NOPREFIX);r.top=std::max(0,int(r.bottom-measured.bottom)/2);
    DrawText(dc,text,-1,&r,DT_WORDBREAK|DT_NOPREFIX);SelectObject(dc,old);
    if(GetFocus()==window&&!(SendMessage(window,WM_QUERYUISTATE,0,0)&UISF_HIDEFOCUS)){GetClientRect(window,&r);InflateRect(&r,-1,-1);DrawFocusRect(dc,&r);}
    if(msg==WM_PAINT)EndPaint(window,&paint);return 0;
  }
  auto result=DefSubclassProc(window,msg,wp,lp);
  if(msg==BM_SETCHECK||msg==BM_CLICK||msg==WM_LBUTTONUP||msg==WM_KEYUP||msg==WM_SETFOCUS||msg==WM_KILLFOCUS||msg==WM_UPDATEUISTATE)InvalidateRect(window,nullptr,TRUE);
  return result;
}
static LRESULT CALLBACK buttonProc(HWND window,UINT msg,WPARAM wp,LPARAM lp,UINT_PTR,DWORD_PTR) {
  if(msg==WM_SETTEXT&&pageMode==6&&GetDlgCtrlID(window)==IDCANCEL)return DefSubclassProc(window,msg,wp,(LPARAM)L"关闭");
  if(msg==WM_WINDOWPOSCHANGING){int id=GetDlgCtrlID(window);auto pos=(WINDOWPOS*)lp;if((id==IDOK&&(progressing()||pageMode==6))||(id==IDCANCEL&&pageMode!=6))pos->flags=(pos->flags&~SWP_SHOWWINDOW)|SWP_HIDEWINDOW;else if(id==IDCANCEL&&pageMode==6)pos->flags=(pos->flags&~SWP_HIDEWINDOW)|SWP_SHOWWINDOW;}
  if(msg==BM_SETSTYLE){auto result=DefSubclassProc(window,msg,(wp&~BS_TYPEMASK)|BS_OWNERDRAW,lp);InvalidateRect(window,nullptr,TRUE);return result;}
  if(msg==WM_STYLECHANGING&&wp==(WPARAM)GWL_STYLE){auto style=(STYLESTRUCT*)lp;style->styleNew=(style->styleNew&~BS_TYPEMASK)|BS_OWNERDRAW;}
  if(msg==WM_UPDATEUISTATE){auto result=DefSubclassProc(window,msg,wp,lp);InvalidateRect(window,nullptr,TRUE);return result;}
  if(msg==WM_MOUSEMOVE&&!GetProp(window,L"hover")){SetProp(window,L"hover",(HANDLE)1);TRACKMOUSEEVENT event={sizeof(event),TME_LEAVE,window,0};TrackMouseEvent(&event);InvalidateRect(window,nullptr,TRUE);}
  if(msg==WM_MOUSELEAVE){RemoveProp(window,L"hover");InvalidateRect(window,nullptr,TRUE);}
  if(msg==WM_GETDLGCODE)return DLGC_BUTTON|((lp&&(((MSG*)lp)->wParam==VK_RETURN||((MSG*)lp)->wParam==VK_ESCAPE))?DLGC_WANTMESSAGE:0)|(GetDlgCtrlID(window)==IDOK?DLGC_DEFPUSHBUTTON:DLGC_UNDEFPUSHBUTTON);
  if(msg==WM_KEYDOWN&&wp==VK_RETURN){SendMessage(window,BM_CLICK,0,0);return 0;}
  if(msg==WM_KEYDOWN&&wp==VK_ESCAPE){PostMessage(mainWindow,WM_COMMAND,IDCANCEL,0);return 0;}
  return DefSubclassProc(window,msg,wp,lp);
}
static void ownerButton(HWND button) {
  SetWindowTheme(button,L"",L"");SetWindowLongPtr(button,GWL_STYLE,(GetWindowLongPtr(button,GWL_STYLE)&~(BS_TYPEMASK|WS_BORDER))|BS_OWNERDRAW);SetWindowLongPtr(button,GWL_EXSTYLE,GetWindowLongPtr(button,GWL_EXSTYLE)&~(WS_EX_CLIENTEDGE|WS_EX_STATICEDGE|WS_EX_DLGMODALFRAME));SendMessage(button,WM_SETFONT,(WPARAM)regular,TRUE);SetWindowSubclass(button,buttonProc,2,0);
}
static void drawButton(DRAWITEMSTRUCT* item) {
  int id=GetDlgCtrlID(item->hwndItem);bool primary=id==IDOK||(id==IDCANCEL&&pageMode==6),close=id==60001;
  bool disabled=(item->itemState&ODS_DISABLED)!=0,pressed=(item->itemState&ODS_SELECTED)!=0,hover=GetProp(item->hwndItem,L"hover")!=nullptr;
  RECT r=item->rcItem;paintField(item->hwndItem,item->hDC);SetBkMode(item->hDC,TRANSPARENT);
  if(close){bool active=(hover||pressed)&&!disabled;
    if(active){HBRUSH brush=CreateSolidBrush(pressed?RGB(168,36,24):RGB(196,43,28));FillRect(item->hDC,&r,brush);DeleteObject(brush);}
    SetTextColor(item->hDC,active?RGB(255,255,255):disabled||GetForegroundWindow()!=mainWindow?RGB(160,162,165):RGB(70,72,76));auto font=SelectObject(item->hDC,closeFont);DrawText(item->hDC,L"\xe8bb",1,&r,DT_CENTER|DT_VCENTER|DT_SINGLELINE);SelectObject(item->hDC,font);
  }else{
    roundRect(item->hDC,r,px(6),primary?(disabled?Color(161,162,164):pressed?Color(12,13,15):hover?Color(57,58,60):Color(23,24,26)):(pressed?Color(230,232,227):hover?Color(240,241,238):Color(252,252,251)),primary?Color(0,0,0,0):Color(220,222,219));
    SetTextColor(item->hDC,primary?RGB(255,255,255):disabled?RGB(180,181,183):RGB(79,84,88));wchar_t text[64];GetWindowText(item->hwndItem,text,64);
    for(unsigned i=0;text[i]&&text[i+1];++i)if(text[i]==L'('&&text[i+1]==L'&'){text[i]=0;break;}
    auto old=SelectObject(item->hDC,regular);DrawText(item->hDC,text,-1,&r,DT_CENTER|DT_VCENTER|DT_SINGLELINE);SelectObject(item->hDC,old);
  }
  if((item->itemState&ODS_FOCUS)&&!(SendMessage(item->hwndItem,WM_QUERYUISTATE,0,0)&UISF_HIDEFOCUS)){InflateRect(&r,-px(3),-px(3));DrawFocusRect(item->hDC,&r);}
}
static int percent(HWND bar) { PBRANGE range={};SendMessage(bar,PBM_GETRANGE,FALSE,(LPARAM)&range);int position=int(SendMessage(bar,PBM_GETPOS,0,0));return range.iHigh>range.iLow?std::clamp(MulDiv(position-range.iLow,100,range.iHigh-range.iLow),0,100):0; }
static LRESULT CALLBACK progressProc(HWND window,UINT msg,WPARAM wp,LPARAM lp,UINT_PTR,DWORD_PTR) {
  if(msg==WM_ERASEBKGND)return 1;
  if(msg==WM_PAINT){PAINTSTRUCT paint;HDC dc=BeginPaint(window,&paint);RECT r;GetClientRect(window,&r);HBRUSH track=CreateSolidBrush(RGB(229,231,225)),ink=CreateSolidBrush(RGB(23,24,26));FillRect(dc,&r,track);r.right=MulDiv(r.right,percent(window),100);FillRect(dc,&r,ink);DeleteObject(track);DeleteObject(ink);EndPaint(window,&paint);return 0;}
  auto result=DefSubclassProc(window,msg,wp,lp);
  if(msg==PBM_SETPOS||msg==PBM_DELTAPOS||msg==PBM_STEPIT||msg==PBM_SETRANGE||msg==PBM_SETRANGE32){wchar_t text[16];swprintf_s(text,L"%d%%",percent(window));SetWindowText(GetDlgItem(activePage,60005),text);InvalidateRect(window,nullptr,FALSE);}
  return result;
}
static LRESULT CALLBACK hiddenChromeProc(HWND window,UINT msg,WPARAM wp,LPARAM lp,UINT_PTR,DWORD_PTR) {
  if(msg==WM_WINDOWPOSCHANGING&&window!=activePage){auto pos=(WINDOWPOS*)lp;pos->flags=(pos->flags&~SWP_SHOWWINDOW)|SWP_HIDEWINDOW;}
  return DefSubclassProc(window,msg,wp,lp);
}
static LRESULT CALLBACK skinProc(HWND window,UINT msg,WPARAM wp,LPARAM lp,UINT_PTR,DWORD_PTR) {
  if(window==activePage&&msg==WM_WINDOWPOSCHANGING){auto pos=(WINDOWPOS*)lp;pos->x=0;pos->y=0;pos->cx=px(W);pos->cy=px(H);pos->hwndInsertAfter=HWND_BOTTOM;pos->flags&=~(SWP_NOMOVE|SWP_NOSIZE|SWP_NOZORDER);}
  if(msg==WM_ERASEBKGND){paintField(window,(HDC)wp);return 1;}
  if(msg==WM_CTLCOLORSTATIC||msg==WM_CTLCOLOREDIT||msg==WM_CTLCOLORDLG){HDC dc=(HDC)wp;SetBkMode(dc,TRANSPARENT);SetTextColor(dc,RGB(79,84,88));if(msg==WM_CTLCOLOREDIT)SetBkColor(dc,RGB(252,252,251));return(LRESULT)white;}
  if(msg==WM_DRAWITEM){drawButton((DRAWITEMSTRUCT*)lp);return TRUE;}
  if(window==mainWindow){
    if(msg==WM_APP+20){Skin(window,activePage,(const wchar_t*)lp,6);return 0;}
    if(msg==WM_DPICHANGED){dpi=HIWORD(wp);layout((RECT*)lp);return 0;}
    if(msg==WM_DISPLAYCHANGE||msg==WM_SETTINGCHANGE){layout();return 0;}
    if(msg==WM_TIMER&&wp==60010){if(extraSpace()!=reservedExtra)layout();BOOL animate=TRUE;SystemParametersInfo(SPI_GETCLIENTAREAANIMATION,0,&animate,0);ULONGLONG now=GetTickCount64();if(animate&&IsWindowVisible(window)&&!IsIconic(window)){fieldTime+=std::min<ULONGLONG>(100,now-lastFrame)*.001*1.42;makeField();RECT art={0,0,px(W),px(artHeight)};RedrawWindow(window,&art,nullptr,RDW_INVALIDATE|RDW_ALLCHILDREN|RDW_NOERASE);}lastFrame=now;return 0;}
    if(msg==WM_CLOSE){if(!progressing())SendMessage(window,WM_COMMAND,IDCANCEL,0);return 0;}
    if(msg==WM_COMMAND&&LOWORD(wp)==60001){if(!progressing())SendMessage(window,WM_COMMAND,IDCANCEL,0);return 0;}
    if(msg==WM_ACTIVATE)InvalidateRect(GetDlgItem(window,60001),nullptr,TRUE);
    if(msg==WM_DESTROY){KillTimer(window,60010);if(field){DeleteObject(field);field=nullptr;}for(auto font:{regular,titleFont,mono,closeFont})if(font)DeleteObject(font);if(wordmarkResource)RemoveFontMemResourceEx(wordmarkResource);if(white)DeleteObject(white);if(graphicsToken)GdiplusShutdown(graphicsToken);}
  }
  if(msg==WM_NCHITTEST){auto hit=DefSubclassProc(window,msg,wp,lp);if(hit==HTCLIENT){POINT p={GET_X_LPARAM(lp),GET_Y_LPARAM(lp)};RECT close;GetWindowRect(GetDlgItem(mainWindow,60001),&close);if(PtInRect(&close,p))return HTCLIENT;ScreenToClient(mainWindow,&p);if(p.y>=0&&p.y<px(TITLE))return window==mainWindow?HTCAPTION:HTTRANSPARENT;}return hit;}
  return DefSubclassProc(window,msg,wp,lp);
}
static HWND label(HWND parent,int id,const wchar_t* text) {
  HWND control=CreateWindow(L"STATIC",text,WS_CHILD|WS_VISIBLE|SS_NOPREFIX,0,0,0,0,parent,(HMENU)(INT_PTR)id,skinModule,nullptr);SendMessage(control,WM_SETFONT,(WPARAM)regular,TRUE);SetWindowSubclass(control,labelProc,4,0);return control;
}
extern "C" void __stdcall Skin(HWND parent,HWND page,const wchar_t* message,int mode) {
  activePage=page;pageMode=mode;pathField=nullptr;
  if(progressing())SetProp(parent,L"progress",(HANDLE)1);else RemoveProp(parent,L"progress");
  if(!mainWindow){mainWindow=parent;dpi=GetDpiForWindow(parent);white=CreateSolidBrush(RGB(252,252,251));
    GdiplusStartupInput input;GdiplusStartup(&graphicsToken,&input,nullptr);
    HRSRC font=FindResource(skinModule,MAKEINTRESOURCE(501),RT_RCDATA);DWORD count=0;
    if(font)wordmarkResource=AddFontMemResourceEx(LockResource(LoadResource(skinModule,font)),SizeofResource(skinModule,font),nullptr,&count);hasWordmark=count>0;
    SetWindowLongPtr(parent,GWL_STYLE,WS_POPUP|WS_SYSMENU|WS_CLIPCHILDREN);SetWindowLongPtr(parent,GWL_EXSTYLE,WS_EX_APPWINDOW);
    SetDialogDpiChangeBehavior(parent,DDC_DISABLE_ALL,DDC_DISABLE_ALL);
    SetWindowPos(parent,nullptr,0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOZORDER|SWP_FRAMECHANGED);
    int corner=2;COLORREF border=RGB(213,214,210);DWMNCRENDERINGPOLICY policy=DWMNCRP_ENABLED;MARGINS margins={1,1,1,1};
    DwmSetWindowAttribute(parent,DWMWA_NCRENDERING_POLICY,&policy,sizeof policy);DwmExtendFrameIntoClientArea(parent,&margins);DwmSetWindowAttribute(parent,33,&corner,sizeof corner);fallbackBorder=FAILED(DwmSetWindowAttribute(parent,34,&border,sizeof border));
    SetWindowSubclass(parent,skinProc,1,0);
    HWND close=CreateWindow(L"BUTTON",L"关闭",WS_CHILD|WS_VISIBLE|WS_TABSTOP|BS_OWNERDRAW,0,0,0,0,parent,(HMENU)60001,skinModule,nullptr);ownerButton(close);
    SendMessage(parent,WM_CHANGEUISTATE,MAKEWPARAM(UIS_SET,UISF_HIDEFOCUS),0);lastFrame=GetTickCount64();SetTimer(parent,60010,66,nullptr);
  }
  HWND next=GetDlgItem(parent,IDOK),cancel=GetDlgItem(parent,IDCANCEL);ownerButton(next);ownerButton(cancel);ShowWindow(GetDlgItem(parent,3),SW_HIDE);ShowWindow(next,progressing()||mode==6?SW_HIDE:SW_SHOW);ShowWindow(cancel,mode==6?SW_SHOW:SW_HIDE);EnableWindow(cancel,!progressing());SendMessage(parent,DM_SETDEFID,mode==6?IDCANCEL:IDOK,0);
  for(HWND child=GetWindow(parent,GW_CHILD);child;child=GetWindow(child,GW_HWNDNEXT)){int id=GetDlgCtrlID(child);if(child!=page&&child!=next&&child!=cancel&&id!=60001){SetWindowSubclass(child,hiddenChromeProc,6,0);ShowWindow(child,SW_HIDE);}}
  SetDialogDpiChangeBehavior(page,DDC_DISABLE_ALL,DDC_DISABLE_ALL);SetWindowLongPtr(page,GWL_STYLE,GetWindowLongPtr(page,GWL_STYLE)|WS_CLIPSIBLINGS|WS_CLIPCHILDREN);SetWindowSubclass(page,skinProc,1,0);ShowWindow(page,SW_SHOW);
  if(!GetDlgItem(page,60002))label(page,60002,L"XwX Deck");
  if(progressing()){
    HWND bar=GetDlgItem(page,1004);
    for(HWND child=GetWindow(page,GW_CHILD);child;child=GetWindow(child,GW_HWNDNEXT)){int id=GetDlgCtrlID(child);if(id!=1004&&id!=60002){SetWindowSubclass(child,hiddenChromeProc,6,0);ShowWindow(child,SW_HIDE);}}
    label(page,60004,mode==5?L"卸载中":L"安装中");label(page,60005,L"0%");
    SetWindowTheme(bar,L"",L"");SetWindowLongPtr(bar,GWL_STYLE,GetWindowLongPtr(bar,GWL_STYLE)&~WS_BORDER);SetWindowLongPtr(bar,GWL_EXSTYLE,GetWindowLongPtr(bar,GWL_EXSTYLE)&~WS_EX_CLIENTEDGE);SetWindowSubclass(bar,progressProc,7,0);ShowWindow(bar,SW_SHOW);
  }
  if(mode==6){ShowWindow(GetDlgItem(page,1004),SW_HIDE);ShowWindow(GetDlgItem(page,60004),SW_HIDE);ShowWindow(GetDlgItem(page,60005),SW_HIDE);HWND reason=label(page,60006,message);SetProp(reason,L"error",(HANDLE)1);SetWindowText(cancel,L"关闭");}
  EnableMenuItem(GetSystemMenu(parent,FALSE),SC_CLOSE,MF_BYCOMMAND|(progressing()?MF_GRAYED:MF_ENABLED));DrawMenuBar(parent);EnableWindow(GetDlgItem(parent,60001),!progressing());
  layout();
}
extern "C" void __stdcall Field(HWND window,int kind) {
  SetProp(window,L"fieldKind",(HANDLE)INT_PTR(kind+1));SendMessage(window,WM_SETFONT,(WPARAM)regular,TRUE);
  if(kind==3)SetProp(window,L"error",(HANDLE)1);
  if(kind==0){pathField=window;SetWindowTheme(window,L"",L"");SetWindowLongPtr(window,GWL_STYLE,GetWindowLongPtr(window,GWL_STYLE)&~WS_BORDER);SetWindowLongPtr(window,GWL_EXSTYLE,GetWindowLongPtr(window,GWL_EXSTYLE)&~WS_EX_CLIENTEDGE);SendMessage(window,WM_SETFONT,(WPARAM)mono,TRUE);SendMessage(window,EM_SETMARGINS,EC_LEFTMARGIN|EC_RIGHTMARGIN,0);SetWindowSubclass(window,editProc,3,0);SetWindowPos(window,nullptr,0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOZORDER|SWP_FRAMECHANGED);}
  else if(kind==1)ownerButton(window);
  else if(kind==9||kind==10)SetWindowSubclass(window,checkboxProc,8,0);
  else SetWindowSubclass(window,labelProc,4,0);
  layout();
}
// NSIS executes sections on a worker. Create failure controls on their owner's UI thread.
extern "C" void __stdcall Failure(HWND parent,const wchar_t* message) {
  SendMessage(parent,WM_APP+20,0,(LPARAM)message);
}
