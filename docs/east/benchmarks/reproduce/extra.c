// 同一工作负载只切换实验分支已经提供的编译开关。
#define _start original_start
#include "bench.c"
#undef _start
static void mixed(){
 long workers[4];U latency[16];U t0=now();
 for(int i=0;i<4;i++){
    long p=spawn();CHECK(p>=0);
    if(!p){volatile U x=1;for(int j=0;j<26000000;j++)x=x*1664525+1013904223;done(0);}
    workers[i]=p;
 }
 sc(124,0,0,0);
 for(int i=0;i<16;i++){
    U t=now();long p=spawn();CHECK(p>=0);
    if(!p)done(0);
    wait_for(p);latency[i]=now()-t;
 }
 for(int i=0;i<4;i++)wait_for(workers[i]);
 emit("makespan",4,1,now()-t0);
 for(int i=0;i<16;i++)emit("short",i,1,latency[i]);
}
static void io4(){
 for(int i=0;i<4096;i++)block[i]=(B)i;
 int f=file_open(1);CHECK(f>=0);
 U t=now();
 for(int i=0;i<32;i++)move(WRITE,f,4096);
 CHECK(sc(CLOSE,f,0,0)==0);
 U elapsed=now()-t;
 f=file_open(0);CHECK(f>=0);U sum=0;
 for(int i=0;i<32;i++){
   move(READ,f,4096);
   for(int j=0;j<4096;j++)sum+=block[j];
 }
 CHECK(sum==512UL*32640);sc(CLOSE,f,0,0);
 emit("bulk",4096,131072,elapsed);
}
__attribute__((section(".text.entry"))) void _start(){
 emit("start",PAGES,0,now());
#ifdef SCHED
 mixed();
#elif defined(IPC)
 pipe_test(0);pipe_test(16);pipe_test(64);pipe_test(512);pipe_test(4096);
#else
 io4();
#endif
 emit("done",PAGES,0,now());for(;;){}
}
