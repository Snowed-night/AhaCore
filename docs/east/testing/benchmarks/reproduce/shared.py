# 从 lab3_answer 分支调用平台原生 perf.d 工作负载。
from pathlib import Path
import os,sys,json,re,hashlib
here=Path.cwd()
out=here/'shared';out.mkdir(exist_ok=True)
repo=Path(sys.argv[1]).resolve()
sys.path.insert(0,str(repo/'UTtests'))
os.chdir(repo)
from qemu import run_app,build_kernel
build_kernel(chapter=8,extra_env={'PIPE_MODE':'block','PIPE_COPY':'slice','LOG':''})
kernel=repo/'os/target/riscv64gc-unknown-none-elf/release/os.bin'
for rep in range(10):
    data,meta=run_app('ch5b_lab2_perf',kernel=kernel,case_key='4',timeout=25)
    meta['kernel']=hashlib.sha256(kernel.read_bytes()).hexdigest()
    (out/f'{rep:02d}.log').write_text(data)
    (out/f'{rep:02d}.json').write_text(json.dumps(meta))
    print(rep,meta,flush=True)
    if not meta['exit_ok'] or 'LAB2_PERF.Q4' not in data:break
