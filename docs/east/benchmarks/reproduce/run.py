# 串行冷启动。同一 CPU，使用临时磁盘副本，在来宾中读 time 寄存器。
import subprocess as sp,time,selectors,os,sys,random,re,json,hashlib,shutil,tempfile
from pathlib import Path
def digest(p):
    return hashlib.sha256(Path(p).read_bytes()).hexdigest()
def run(name,rep,d):
    k,p=name.rsplit('-',1)
    kernel='out/'+name
    cmd=['taskset','-c','6,8','qemu-system-riscv64','-machine','virt','-smp','1','-m','1G' if k=='linux' else '128M','-no-reboot','-display','none','-serial','stdio','-monitor','none']
    disk=None
    if k=='cosmos':
        image='out/cosmos.bin'
        cmd[cmd.index('128M')]='4G'
        cmd+=['-kernel',image,'-drive','file=cosmos.img,if=none,format=raw,id=c,snapshot=on','-device','virtio-blk-device,drive=c,bus=virtio-mmio-bus.0','-netdev','user,id=n,restrict=on','-device','virtio-net-device,netdev=n']
    elif k=='xv6':
        image='xv6/kernel/kernel'
        cmd+=['-bios','none','-kernel',image,'-global','virtio-mmio.force-legacy=false']
        disk=kernel+'.img'
    elif k=='linux':
        cmd[cmd.index('1G')] = os.getenv('CROSS_GUEST_RAM', '1G')
        image='Image'
        cmd+=['-kernel',image,'-initrd',kernel+'.cpio','-append','console=ttyS0 panic=-1 quiet']
    else:
        image='out/'+k+'.bin' if k.startswith('rc9') else kernel+'.bin'
        cmd+=['-bios',('rc9' if k.startswith('rc9') else 'aha')+'/bootloader/rustsbi-qemu.bin','-device','loader,file='+image+',addr=0x80200000']
        if k.startswith('rc9'):disk=kernel+'.img'
        if k.startswith('aha'):disk='out/empty.img'
    if disk:
        cmd+=['-drive','file=out/work.img,if=none,id=d,format=raw,cache=writeback','-device','virtio-blk-device,drive=d'+(',bus=virtio-mmio-bus.0' if k=='xv6' else '')]
        shutil.copyfile(disk,'out/work.img')
    if k.startswith('rc9'):
        cmd+=['-device','virtio-gpu-device','-device','virtio-keyboard-device','-device','virtio-mouse-device','-device','virtio-net-device,netdev=n','-netdev','user,id=n,restrict=on']
    dest=d/f'{rep:02d}-{name}'
    log=b''
    t0=time.monotonic()
    with sp.Popen(cmd,stdin=sp.DEVNULL,stdout=sp.PIPE,stderr=sp.STDOUT) as vm,selectors.DefaultSelector() as sel:
        sel.register(vm.stdout,selectors.EVENT_READ)
        try:
            while time.monotonic()-t0 < float(os.getenv('LIMIT','30')) and len(log)<500000:
                if not sel.select(.25):continue
                v=os.read(vm.stdout.fileno(),65536)
                if not v:break
                log+=v
                if re.search(rb'XC (done|FAIL) [^\n]+\n',log):break
                if b'panicked at' in log or b'panic:' in log:
                    time.sleep(.12);break
        finally:
            vm.terminate()
            try:log+=vm.communicate(timeout=1)[0]
            except sp.TimeoutExpired:vm.kill();log+=vm.communicate()[0]
    dest.with_suffix('.log').write_bytes(log)
    ok=b'XC done ' in log and b'XC FAIL' not in log
    info=dict(rep=rep,system=k,pages=int(p),ok=ok,cmd=cmd,host_s=time.monotonic()-t0,kernel=digest(image),elf=digest(kernel+'.elf'),disk=digest(disk) if disk else None)
    dest.with_suffix('.json').write_text(json.dumps(info))
    print(name,rep,ok,round(info['host_s'],2),log[-340:] if not ok else '',flush=True)
if __name__=='__main__':
    d=Path(sys.argv[1]);d.mkdir(exist_ok=True)
    for rep in range(int(sys.argv[2])):
        order=sys.argv[3:]
        random.Random(1037+rep).shuffle(order)
        for name in order:run(name,rep,d)
