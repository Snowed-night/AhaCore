# 使用同一静态 ELF 在 AhaCore 兼容分支与 RV64 Linux 上交替复测。
import os,subprocess as sp,shutil,sys,json,hashlib,time
from pathlib import Path
from run import run,digest
base=Path(os.environ.get('OSCOMP_HOME','../quartile-resources')).resolve()
os.environ['OSCOMP_HOME']=str(base)
out=Path(sys.argv[1]);out.mkdir(exist_ok=True)
tag=sys.argv[1]
include_cosmos = tag in ('cos', 'matched')
if tag == 'matched':
    os.environ['CROSS_GUEST_RAM'] = '4G'
def adapter(rep):
    probe=Path("out/linux-256.elf")
    shutil.copyfile(probe,'adapter/target/probe')
    name=f'{tag}-aha-{rep:02d}'
    cmd=['taskset','-c','6,8','python3','adapter/run.py','basic-musl',name,'--native-qemu','--probe','--no-score','--timeout','20']
    v=sp.run(cmd,capture_output=True)
    path=base/'results'/name
    dst=out/f'{rep:02d}-compat-256'
    log=(path/'serial.log').read_bytes()
    ok=v.returncode==0 and b'XC done' in log and b'XC FAIL' not in log
    dst.with_suffix('.log').write_bytes(log)
    dst.with_suffix('.json').write_text(json.dumps(dict(rep=rep,system='compat',pages=256,ok=ok,cmd=cmd,kernel=digest('adapter/target/kernel-rv'),elf=digest(probe),details=json.loads((path/'run.json').read_bytes()))))
    print(name,ok,flush=True)
for i in range(int(sys.argv[2])):
    if i%2:adapter(i)
    if include_cosmos and i%2==0:run('cosmos-256',i,out)
    run('linux-256',i,out)
    if include_cosmos and i%2:run('cosmos-256',i,out)
    if i%2==0:adapter(i)
