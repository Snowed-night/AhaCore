"""Lab 5（块设备 I/O）评分脚本入口，转发至沿用旧编号的 grade_lab4.py。"""

import runpy
import sys
from pathlib import Path


if __name__ == "__main__":
    target = Path(__file__).resolve().with_name("grade_lab4.py")
    sys.path.insert(0, str(target.parent))
    sys.argv = [str(target), *sys.argv[1:]]
    runpy.run_path(str(target), run_name="__main__")
