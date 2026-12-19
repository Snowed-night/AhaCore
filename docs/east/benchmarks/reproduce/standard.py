# 国赛镜像选项。每次均取同一目录下的测例；独立于正式判分。
from pathlib import Path
import subprocess as sp,sys,os,time,shutil,re,json,selectors
from run import digest
root=Path(os.getenv('OSCOMP_HOME','../quartile-resources')).resolve()
os.environ["OSCOMP_HOME"]=str(root)
assets=root/'image/musl'
commands=['./lmbench_all lat_syscall -P 1 -N 3 null','./lmbench_all lat_pipe -P 1 -N 3','./lmbench_all lat_proc -P 1 -N 3 fork','./pipe 1','./context1 1','./iozone -i 0 -i 1 -s 128k -r 4k -f /tmp/xi']
work=Path(sys.argv[1]);work.mkdir(exist_ok=True)
script='cd /musl\nexport ENOUGH=20000 TIMING_O=0 LOOP_O=0\n'+''.join(f'echo BEGIN_{i}\n{c}\necho END_{i}_$?\n' for i,c in enumerate(commands))+'echo STANDARD_DONE\n'
data=['busybox','lmbench_all','pipe','context1','iozone','lib/libc.so']
(work/'commands.txt').write_text(script)
(work/'assets.json').write_text(json.dumps({n:digest(assets/n) for n in data}))
exec(Path('init.py').read_text().split("entry('init',")[0])
for name in ['musl','tmp','lib','proc','bin']:entry(name,0o040755)
entry('dev/null',0o020666,b'',1,3)
entry('dev/zero',0o020666,b'',1,5)
for name in data:
    entry('musl/'+name if '/' not in name else 'lib/ld-musl-riscv64-sf.so.1',0o100755,(assets/name).read_bytes())
entry('init',0o100755,('#!/musl/busybox sh\n/musl/busybox mount -t proc proc /proc\n'+script+'while true;do /musl/busybox sleep 2;done\n').encode())
entry('TRAILER!!!',0)
Path('out/standard.cpio').write_bytes(a+bytes(-len(a)%512))
def one(i,system):
    dst=work/f'{i:02d}-{system}.log'
    cmd=['taskset','-c','6,8']
    if system=='linux':
        cmd+=['qemu-system-riscv64','-machine','virt','-smp','1','-m','1G','-no-reboot','-display','none','-serial','stdio','-monitor','none','-kernel','Image','-initrd','out/standard.cpio','-append','console=ttyS0 quiet panic=-1']
        log=b''
        with sp.Popen(cmd,stdout=sp.PIPE,stderr=sp.STDOUT) as proc, selectors.DefaultSelector() as sel:
            t=time.monotonic()
            sel.register(proc.stdout,selectors.EVENT_READ)
            while time.monotonic()-t<55 and sel.select(30):
                b=os.read(proc.stdout.fileno(),4096)
                if not b:break
                log+=b
                if b'STANDARD_DONE' in log:break
            proc.terminate()
        dst.write_bytes(log)
    else:
        label=f'xc-{work.name}-{i}'
        cmd+=['python3','adapter/run.py','lmbench-musl',label,'--no-score','--native-qemu','--timeout','55','--diag','./busybox','sh','-c',script.strip().replace('\n','; ')]
        res=sp.run(cmd,capture_output=True)
        d=root/'results'/label
        if not (d/'serial.log').exists():raise RuntimeError(res.stderr)
        shutil.copy(d/'serial.log',dst)
        shutil.copy(d/'run.json',dst.with_suffix('.json'))
    text=dst.read_bytes()
    print(dst, re.findall(rb'END_\d+_\d+',text),b'STANDARD_DONE' in text,flush=True)
for i in range(int(sys.argv[2])):
    for k in (['linux','compat'] if i%2==0 else ['compat','linux']):one(i,k)
