# 将与兼容分支共用的静态测例打包为 Linux initramfs。
import sys,pathlib
name=sys.argv[1]
a=bytearray()
def entry(path,mode,blob=b'',major=0,minor=0):
    path=path.encode()+b'\x00'
    a.extend(b'070701'+''.join('%08x'%x for x in [len(a)+1,mode,0,0,1,0,len(blob),0,0,major,minor,len(path),0]).encode()+path)
    a.extend(bytes(-len(a)%4));a.extend(blob);a.extend(bytes(-len(a)%4))
entry('dev',0o040755)
entry('dev/console',0o020600,b'',5,1)
entry('init',0o100755,pathlib.Path(name+'.elf').read_bytes())
entry('TRAILER!!!',0)
pathlib.Path(name+'.cpio').write_bytes(a+bytes(-len(a)%512))
