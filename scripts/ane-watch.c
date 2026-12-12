// Runs a command and polls which Apple silicon units look busy while it runs:
// the Neural Engine (its driver power state), the GPU (utilization), and CPU
// time. It needs no root, so it shows whether a unit was awake, not how many
// watts it drew; `sudo powermetrics --samplers cpu_power,gpu_power,ane_power`
// gives watts. It waits for the Neural Engine to power down first, because it
// stays awake for seconds after any use.
//
// clang -O2 scripts/ane-watch.c -o ane-watch -framework IOKit -framework CoreFoundation
// ane-watch <command> [args...]
#include <IOKit/IOKitLib.h>
#include <CoreFoundation/CoreFoundation.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>
#include <sys/wait.h>
#include <sys/resource.h>
#include <time.h>
static double now(void){struct timespec t;clock_gettime(CLOCK_MONOTONIC,&t);return t.tv_sec+t.tv_nsec*1e-9;}
static int ane_state(io_service_t s){
  CFDictionaryRef pm=IORegistryEntryCreateCFProperty(s,CFSTR("IOPowerManagement"),NULL,0); if(!pm)return -1;
  int v=-1; CFNumberRef n=CFDictionaryGetValue(pm,CFSTR("CurrentPowerState")); if(n)CFNumberGetValue(n,kCFNumberIntType,&v); CFRelease(pm); return v;}
static int gpu_util(io_service_t g){
  CFDictionaryRef ps=IORegistryEntryCreateCFProperty(g,CFSTR("PerformanceStatistics"),NULL,0); if(!ps)return -1;
  int v=-1; CFNumberRef n=CFDictionaryGetValue(ps,CFSTR("Device Utilization %")); if(n)CFNumberGetValue(n,kCFNumberIntType,&v); CFRelease(ps); return v;}
int main(int argc,char**argv){
  io_service_t ane=IOServiceGetMatchingService(0,IOServiceMatching("H11ANEIn"));
  io_service_t gpu=IOServiceGetMatchingService(0,IOServiceMatching("AGXAccelerator"));
  double w0=now(); while(ane_state(ane)>0 && now()-w0<40) usleep(100000); if(ane_state(ane)>0) fprintf(stderr,"[ANE never went idle]\n"); else fprintf(stderr,"[ANE idle after %.1fs]\n",now()-w0);
  pid_t p=fork(); if(!p){execvp(argv[1],argv+1);_exit(127);}
  double t0=now(); double first=-1; long n=0,aneOn=0,gsum=0,gmax=0,gOn=0; int st; struct rusage ru;
  while(1){
    pid_t r=wait4(p,&st,WNOHANG,&ru); if(r==p)break;
    n++; if(ane_state(ane)>0){aneOn++; if(first<0)first=now()-t0;} int g=gpu_util(gpu); if(g>=0){gsum+=g;if(g>gmax)gmax=g;if(g>5)gOn++;}
    usleep(20000);}
  double w=now()-t0; double cpu=ru.ru_utime.tv_sec+ru.ru_utime.tv_usec*1e-6+ru.ru_stime.tv_sec+ru.ru_stime.tv_usec*1e-6;
  printf("wall %.1fs | child cpu %.1fs (%.0f%% of one core) | ANE powered %.0f%% of %ld polls (first on at %.2fs) | GPU util mean %.0f%% max %ld%% (>5%% in %.0f%% polls)\n",
    w,cpu,100*cpu/w,100.0*aneOn/n,n,first,(double)gsum/n,gmax,100.0*gOn/n);
  return 0;}
