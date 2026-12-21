// 同一份 RV64 用户程序。仅系统调用适配层按内核接口编译。
typedef unsigned long U;
typedef unsigned char B;
#ifdef XV
enum {FORK=1,EXIT=2,WAIT=3,PIPE=4,READ=5,PID=11,WRITE=16,CLOSE=21};
#else
enum {FORK=220,EXIT=93,WAIT=260,PIPE=59,READ=63,PID=172,WRITE=64,CLOSE=57};
#endif
#if defined(XV) || defined(LINUX)
typedef int FD;
#else
typedef long FD;
#endif
static inline long sc(long id,long x,long y,long z){
 register long a0 asm("a0")=x,a1 asm("a1")=y,a2 asm("a2")=z,a3 asm("a3")=0,a4 asm("a4")=0,a7 asm("a7")=id;
 asm volatile("ecall":"+r"(a0):"r"(a1),"r"(a2),"r"(a3),"r"(a4),"r"(a7):"memory");
 return a0;
}
static inline U now(){U t;asm volatile("rdtime %0":"=r"(t)::"memory");return t;}
static char line[160];static int pos;
static void put(const char*s){while(*s)line[pos++]=*s++;}
static void num(U n){if(n>=10)num(n/10);line[pos++]='0'+n%10;}
static void emit(const char*s,U arg,U n,U ticks){
 pos=0; put("XC ");put(s);put(" ");num(arg);put(" ");num(n);put(" ");num(ticks);put("\n");sc(WRITE,1,(long)line,pos);
}
static void done(int x){sc(EXIT,x,0,0);for(;;){}}
#define CHECK(c) do{if(!(c)){emit("FAIL",__LINE__,0,0);done(1);}}while(0)
static long spawn(void){
#ifdef LINUX
 return sc(FORK,17,0,0);
#else
 return sc(FORK,0,0,0);
#endif
}
static void wait_for(long p){
 int status=-1;long v;
#ifdef XV
 v=sc(WAIT,(long)&status,0,0);
#else
 do{v=sc(WAIT,p,(long)&status,0);if(v==-2)sc(124,0,0,0);}while(v==-2);
#endif
 CHECK(v==p&&status==0);
}
#ifndef PAGES
#define PAGES 256
#endif
static volatile B mem[PAGES*4096] __attribute__((aligned(4096)));
static void fork_test(int pct){
 int pages=(PAGES*pct+50)/100,n=PAGES>256?8:20;
 U start=now(),calls=0;
 for(int i=0;i<n;i++){
    U a=now();long p=spawn();U b=now();
    if(!p){for(int j=0;j<pages;j++)mem[4096*j]^=7;done(0);}
    CHECK(p>0);calls+=b-a;wait_for(p);
 }
 U end=now();
 for(int j=0;j<PAGES;j++)CHECK(mem[4096*j]==(B)(j+1));
 emit("fork_wait",pct,n,end-start);emit("parent_return",pct,n,calls);
}
static B block[4096] __attribute__((aligned(4096)));
static void move(int op,int fd,int size){
 for(int i=0;i<size;){long k=sc(op,fd,(long)block+i,size-i);
#ifdef LINUX
 if(k==-4)continue;
 if(k<=0)emit("ioerr",op,fd,-k);
#endif
 CHECK(k>0&&k<=size-i);i+=k;}
}
static void pipe_test(int chunk){
 FD a[2],b[2];CHECK(sc(PIPE,(long)a,0,0)==0);CHECK(sc(PIPE,(long)b,0,0)==0);
 int n=chunk?262144/chunk:1024;
 long p=spawn();CHECK(p>=0);
 if(!p){
    block[0]=13;move(WRITE,b[1],1);
    if(chunk){
       U total=0;
       for(int i=0;i<n;i++){move(READ,a[0],chunk);for(int j=0;j<chunk;j++)total+=block[j];}
       CHECK(total==262144*7UL);block[0]=42;move(WRITE,b[1],1);
    }else{
       for(int i=0;i<n;i++){move(READ,a[0],1);block[0]++;move(WRITE,b[1],1);}
    }
    done(0);
 }
 move(READ,b[0],1);CHECK(block[0]==13);
 for(int j=0;j<4096;j++)block[j]=7;
 U start=now();
 if(chunk){
    for(int i=0;i<n;i++)move(WRITE,a[1],chunk);
    move(READ,b[0],1);CHECK(block[0]==42);
 }else{
    for(int i=0;i<n;i++){move(WRITE,a[1],1);move(READ,b[0],1);CHECK(block[0]==(B)(8+i));}
 }
 U end=now();wait_for(p);
 for(int i=0;i<2;i++){sc(CLOSE,a[i],0,0);sc(CLOSE,b[i],0,0);}
 emit(chunk?"stream":"ping",chunk,chunk?262144:n,end-start);
}
static int file_open(int create){
 long name=(long)"xcdata";int mode=create?513:0;
#ifdef XV
 return sc(15,name,mode,0);
#elif defined(RC9)
 return sc(56,name,mode,0);
#else
 return sc(56,-100,name,mode);
#endif
}
static void fs_test(){
 for(int j=0;j<4096;j++)block[j]=j+3;
 int fd=file_open(1);CHECK(fd>=0);U t=now();
 for(int i=0;i<64;i++)move(WRITE,fd,512);
 sc(CLOSE,fd,0,0);emit("write",512,32768,now()-t);
 for(int pass=0;pass<2;pass++){
   int n=pass?16:1;U sum=0;t=now();
   for(int k=0;k<n;k++){
     fd=file_open(0);CHECK(fd>=0);
     for(int i=0;i<64;i++){move(READ,fd,512);for(int j=0;j<512;j++)sum+=block[j];}
     sc(CLOSE,fd,0,0);
   }
   U elapsed=now()-t;CHECK(sum==n*128UL*32640);emit("read",n,n*32768,elapsed);
 }
}
__attribute__((section(".text.entry"))) void _start(){
#ifdef XV
 sc(17,(long)"console",1,0);sc(15,(long)"console",2,0);sc(10,0,0,0);sc(10,0,0,0);
#endif
 emit("start",PAGES,0,now());

 for(int j=0;j<PAGES;j++)mem[j*4096]=j+1;
 long id=sc(PID,0,0,0);U t=now();
 for(int i=0;i<20000;i++)CHECK(sc(PID,0,0,0)==id);
 emit("getpid",0,20000,now()-t);
 fork_test(0);fork_test(10);fork_test(50);fork_test(100);
#if !defined(RC5) && PAGES==256 && !defined(MM)
 pipe_test(0);pipe_test(16);pipe_test(64);pipe_test(512);pipe_test(4096);
#if !defined(LINUX) && !defined(RC9)
 fs_test();
#endif
#endif
 emit("done",PAGES,0,now());
#ifdef LINUX
 done(0);
#else
 for(;;){}
#endif
}
