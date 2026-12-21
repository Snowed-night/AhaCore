"""将每次启动的完整来宾记录转换为冷启动样本与四分位数。"""
import csv,json,statistics as stats,re,sys
from pathlib import Path
from collections import defaultdict
rows=[];fails=[]
def record(group,rep,k,metric,param,value,unit):
    rows.append([group,rep,k,metric,str(param),unit,value])
def check(group):
    for meta in sorted(Path(group).glob('*.json')):
        cfg=json.loads(meta.read_bytes())
        data=meta.with_suffix('.log').read_bytes()
        k=cfg['system'];i=cfg['rep']
        if group=='size':k+='-'+str(cfg['pages'])
        if not cfg['ok'] or b'XC FAIL' in data or b'XC done ' not in data:
            fails.append(str(meta));continue
        sample=defaultdict(list)
        for m,a,n,dt in re.findall(rb'XC (\w+) (\d+) (\d+) (\d+)',data):
            m=m.decode();a,n,dt=map(int,(a,n,dt))
            if m in ('start','done'):continue
            assert n>0 and dt>0
            if m=='short':
                sample[m].append(dt/10)
                continue
            if m in ('stream','read','write','bulk'):
                record(group,i,k,m,a,n*1e7/dt/1048576,'MiB/s')
                if m=='bulk':record(group,i,k,'bulk_ms',a,dt/1e4,'ms')
            else:
                record(group,i,k,m,a,dt/10/n,'us')
            sample[m].append(a)
        if k.startswith('sched-'):
            assert len(sample['short'])==16
            record(group,i,k,'short_mean',16,stats.mean(sample['short']),'us')
            record(group,i,k,'short_max',16,max(sample['short']),'us')
        if group in ('series','comp','cos','matched'):
            assert sample['fork_wait']==[0,10,50,100] and sample['parent_return']==[0,10,50,100] and len(sample['getpid'])==1,meta
        if group!='size' and (k.startswith(('ipc','rc9')) or k in ('xv6','aha','compat','linux','cosmos')):
            assert sample['stream']==[16,64,512,4096] and len(sample['ping'])==1,meta
        if group!='size' and k in ('xv6','aha'):assert sample['read']==[1,16] and sample['write']==[512]
        if group=='extra' and k.startswith('aha-'):assert sample['bulk']==[4096]
        if group=='size':assert sample['fork_wait']==[0,10,50,100]
for g in ('series','extra','comp','cos','matched','schedx','size'):
    check(g)
def standard():
    for f in sorted(Path('standard').glob('*.log')):
        r,k=f.stem.split('-')
        s=f.read_text(errors='replace').replace('\x00','')
        if 'STANDARD_DONE' not in s or len(re.findall(r'END_\d+_0',s))!=6:
            fails.append(str(f));continue
        for key,label in [('lm_null','Simple syscall'),('lm_pipe','Pipe latency'),('lm_fork','Process fork\\+exit')]:
            val=re.search(label+r':\s*([\d.]+) microseconds',s)
            if val:record('std',int(r),k,key,0,float(val[1]),'us')
            else:fails.append(str(f)+key)
        pipe=re.search(r'BEGIN_3.*?COUNT\|(\d+)\|1\|lps.*?END_3_0',s,re.S)
        ctx=re.findall(r'COUNT\|(\d+)\|1\|lps',s.split('BEGIN_4')[-1])
        if pipe:record('std',int(r),k,'ub_pipe',1,int(pipe[1]),'lps')
        if ctx:record('std',int(r),k,'ub_context',1,int(ctx[-1]),'lps')
        io=re.search(r'128\s+4\s+(\d+)\s+(\d+)\s+(\d+)\s+(\d+)',s)
        if io:
            for metric,val in zip(['write','rewrite','read','reread'],io.groups()):record('std',int(r),k,'iozone_'+metric,4,int(val),'kB/s')
standard()
for f in sorted(Path('shared').glob('*.log')):
    if not json.loads(f.with_suffix('.json').read_text())['exit_ok'] or '[PASS] LAB2_PERF.Q4' not in f.read_text():
        fails.append(str(f));continue
    for l in f.read_text().splitlines():
        if 'case=perf.d ' not in l:continue
        p=dict(re.findall(r'(\w+)=(\S+)',l))
        assert p['data_ok']=='1'
        record('shared',int(f.stem),p['path'],'transfer',int(p['bytes']),int(p['bytes'])*1e6/int(p['elapsed_us'])/1048576,'MiB/s')
agg=defaultdict(list)
for group,i,k,m,a,u,v in rows:agg[group,k,m,a,u].append(v)
sumrows=[]
for key,v in sorted(agg.items()):
    q=stats.quantiles(v,n=4,method='inclusive') if len(v)>1 else [v[0]]*3
    sumrows.append([*key,len(v),q[1],q[0],q[2],q[2]-q[0],min(v),max(v)])
for name,header,table in [('raw','group,rep,system,metric,param,unit,value',rows),('summary','group,system,metric,param,unit,n,median,q1,q3,iqr,min,max',sumrows)]:
    with open(name+'.csv','w',encoding='utf8',newline='') as f:
        w=csv.writer(f, lineterminator='\n');w.writerow(header.split(','));w.writerows(table)
print(len(rows),'measurements',len(agg),'groups','invalid:',fails)
for g in ('series','extra','comp','cos','matched','std','shared','schedx','size'):
    for k in sorted({x[1] for x in sumrows if x[0]==g}):
        print(g,k,' '.join(f'{m}{a}={v:.3f}' for t,s,m,a,u,n,v,*_ in sumrows if t==g and s==k and m!='parent_return'))
