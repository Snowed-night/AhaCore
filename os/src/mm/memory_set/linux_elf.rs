//! 装载 RV64 Linux 程序。主程序和解释器分别计算装载偏移。
use super::*;
use alloc::string::String;

const PIE_BASE: usize = 0x1000_0000;
const INTERP_BASE: usize = 0x4000_0000;
const STACK_TOP: usize = USER_ADDRESS_END - 0x0100_0000;
const MAX_STACK: usize = 2 * 1024 * 1024;
const SIGRETURN: usize = USER_ADDRESS_END - 2 * PAGE_SIZE;
const PHENT: usize = 56;

struct Image {
    bias: usize,
    entry: usize,
    end: usize,
    phdr: usize,
    phnum: usize,
}

impl MemorySet {
    /// 返回新地址空间、用户栈顶、入口地址和初始堆顶。
    pub(crate) fn from_linux_elf(
        elf: &[u8],
        interp: Option<&[u8]>,
        argv: &[String],
        env: &[String],
        stack_size: usize,
        ids: [u32; 4],
    ) -> Option<(Self, usize, usize, usize)> {
        if stack_size == 0 || stack_size > MAX_STACK {
            return None;
        }
        let size = stack_size.div_ceil(PAGE_SIZE) * PAGE_SIZE;
        let stack_bottom = STACK_TOP - size;
        let mut mem = Self {
            page_table: PageTable::try_new()?,
            regions: Regions::default(),
            clock: Clock::default(),
            areas: Vec::new(),
            anonymous_pages: BTreeMap::new(),
            file_pages: BTreeMap::new(),
            shm_origins: BTreeMap::new(),
            zero_page: None,
            populate_future: false,
            write_only: BTreeSet::new(),
        };
        mem.page_table
            .try_map(
                VirtAddr::from(TRAMPOLINE).into(),
                PhysAddr::from(strampoline as usize).into(),
                PTEFlags::R | PTEFlags::X,
            )
            .then_some(())?;
        let main = mem.load_image(elf, PIE_BASE)?;
        let (pc, base) = if let Some(bytes) = interp {
            let loader = mem.load_image(bytes, INTERP_BASE)?;
            (loader.entry, loader.bias)
        } else {
            (main.entry, 0)
        };

        // 未指定信号返回桩时，在用户空间执行 rt_sigreturn。
        let restorer = mem
            .map_image_page(
                VirtAddr(SIGRETURN).floor(),
                PTEFlags::U | PTEFlags::R | PTEFlags::X,
            )?
            .get_bytes_array();
        restorer[..4].copy_from_slice(&0x08b00893u32.to_le_bytes()); // li a7, 139
        restorer[4..8].copy_from_slice(&0x00000073u32.to_le_bytes()); // ecall
        unsafe {
            asm!("fence.i");
        }

        // 栈底保留一页不映射的保护区。
        // 栈页首次写入时使用与 fork 相同的 COW 路径分离。
        let zero = Arc::new(frame_alloc()?);
        for vpn in anonymous_page_range(stack_bottom, size)? {
            let flags = PTEFlags::U | PTEFlags::R | PTEFlags::COW;
            mem.page_table.try_map(vpn, zero.ppn, flags).then_some(())?;
            mem.anonymous_pages.insert(vpn, Arc::clone(&zero));
        }
        mem.zero_page = Some(zero);
        mem.try_insert_framed_area(
            TRAP_CONTEXT_BASE.into(),
            TRAMPOLINE.into(),
            MapPermission::R | MapPermission::W,
        )
        .then_some(())?;
        let brk = main.end;
        mem.areas.push(MapArea::new(
            brk.into(),
            brk.into(),
            MapType::Framed,
            MapPermission::U | MapPermission::R | MapPermission::W,
        ));
        let sp = mem.initial_stack(&main, base, argv, env, stack_bottom, ids)?;
        Some((mem, sp, pc, brk))
    }

    /// 装载段和信号返回桩需要在 exec 时填入内容，不进入可换出的匿名页队列。
    fn map_image_page(&mut self, vpn: VirtPageNum, flags: PTEFlags) -> Option<PhysPageNum> {
        let frame = frame_alloc()?;
        let ppn = frame.ppn;
        self.page_table.try_map(vpn, ppn, flags).then_some(())?;
        self.anonymous_pages.insert(vpn, Arc::new(frame));
        Some(ppn)
    }

    fn load_image(&mut self, bytes: &[u8], dyn_base: usize) -> Option<Image> {
        // 按小端读取字段，输入中的 ELF 头不一定自然对齐。
        let header = bytes.get(..64)?;
        if !header.starts_with(b"\x7fELF\x02\x01\x01")
            || half(header, 18) != 243
            || half(header, 54) != PHENT
        {
            return None;
        }
        let bias: usize = match half(header, 16) {
            2 => 0,        // ET_EXEC
            3 => dyn_base, // ET_DYN
            _ => return None,
        };
        let entry = bias.checked_add(word(header, 24))?;
        let phoff = word(header, 32);
        let phnum = half(header, 56);
        let phend = phoff.checked_add(phnum * PHENT)?;
        let table = bytes.get(phoff..phend)?;
        let mut phdr = None;
        let mut end = 0;
        let mut executable = false;
        for ph in table.chunks_exact(PHENT) {
            if dword(ph, 0) != 1 {
                continue;
            } // PT_LOAD
            let offset = word(ph, 8);
            let address = bias.checked_add(word(ph, 16))?;
            let filesz = word(ph, 32);
            let memsz = word(ph, 40);
            let limit = address.checked_add(memsz)?;
            if filesz > memsz
                || address < PAGE_SIZE
                || limit > STACK_TOP - MAX_STACK - PAGE_SIZE
                || offset % PAGE_SIZE != address % PAGE_SIZE
            {
                return None;
            }
            let file_end = offset.checked_add(filesz)?;
            let data = bytes.get(offset..file_end)?;
            if offset <= phoff && file_end >= phend {
                phdr = Some(address + (phoff - offset));
            }
            if memsz == 0 {
                continue;
            }
            let mut flags = PTEFlags::U;
            let perms = dword(ph, 4);
            if perms & 4 != 0 {
                flags |= PTEFlags::R;
            }
            if perms & 2 != 0 {
                flags |= PTEFlags::R | PTEFlags::W;
            }
            if perms & 1 != 0 {
                flags |= PTEFlags::X;
                executable |= (address..limit).contains(&entry);
            }
            if flags == PTEFlags::U {
                return None;
            }
            let pages = VPNRange::new(VirtAddr(address).floor(), VirtAddr(limit).ceil());
            if pages.get_end().0 - pages.get_start().0 > available_frames() {
                return None;
            }
            for vpn in pages {
                let ppn = self.map_image_page(vpn, flags)?;
                // 新页帧已清零，文件末尾到段末尾的区域无需额外填充。
                let page = vpn.0 * PAGE_SIZE;
                let begin = address.max(page);
                let stop = (address + filesz).min(page + PAGE_SIZE);
                if stop > begin {
                    ppn.get_bytes_array()[begin - page..stop - page]
                        .copy_from_slice(&data[begin - address..stop - address]);
                }
            }
            end = end.max(limit.div_ceil(PAGE_SIZE) * PAGE_SIZE);
        }
        executable.then_some(Image {
            bias,
            entry,
            end,
            phdr: phdr?,
            phnum,
        })
    }

    fn initial_stack(
        &mut self,
        main: &Image,
        base: usize,
        argv: &[String],
        env: &[String],
        stack_bottom: usize,
        ids: [u32; 4],
    ) -> Option<usize> {
        if argv.len().checked_add(env.len())? > 16384 {
            return None;
        }
        let mut sp = STACK_TOP;
        let mut words = Vec::new();
        words.push(argv.len());
        for args in [argv, env] {
            for arg in args {
                if arg.as_bytes().contains(&0) {
                    return None;
                }
                sp = sp.checked_sub(arg.len() + 1)?;
                // 栈页初始为零，字符串末尾预留的字节就是结束符。
                if sp < stack_bottom || !self.copy_to_user(sp, arg.as_bytes()) {
                    return None;
                }
                words.push(sp);
            }
            words.push(0);
        }
        let execfn = if argv.is_empty() {
            STACK_TOP - 1
        } else {
            words[1]
        };
        sp = sp.checked_sub(16)? & !15;
        let random = sp;
        if sp < stack_bottom || !self.copy_to_user(sp, crate::loader::random_bytes(16)?) {
            return None;
        }
        words.extend_from_slice(&[
            3,
            main.phdr,
            4,
            PHENT,
            5,
            main.phnum, // AT_PHDR, PHENT, PHNUM
            6,
            PAGE_SIZE,
            7,
            base,
            8,
            0,
            9,
            main.entry,
            11,
            ids[0] as usize,
            12,
            ids[1] as usize,
            13,
            ids[2] as usize,
            14,
            ids[3] as usize, // UID, EUID, GID, EGID
            16,
            0x112d, // RV64 IMAFDC, encoded by ISA letter
            17,
            crate::timer::TICKS_PER_SEC,
            23,
            usize::from(ids[0] != ids[1] || ids[2] != ids[3]), // AT_SECURE
            25,
            random,
            31,
            execfn,
            0,
            0,
        ]);
        sp = sp.checked_sub(words.len() * 8)? & !15;
        if sp < stack_bottom {
            return None;
        }
        let stack: Vec<u8> = words.into_iter().flat_map(usize::to_le_bytes).collect();
        self.copy_to_user(sp, &stack).then_some(sp)
    }
}

// 偏移量对应已经校验过大小的 ELF64 文件头和程序头。
fn half(data: &[u8], off: usize) -> usize {
    u16::from_le_bytes(data[off..off + 2].try_into().unwrap()) as usize
}
fn dword(data: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(data[off..off + 4].try_into().unwrap())
}
fn word(data: &[u8], off: usize) -> usize {
    usize::from_le_bytes(data[off..off + 8].try_into().unwrap())
}

impl MemorySet {
    /// 遍历当前页表，合并权限相同且相邻的映射。
    pub(crate) fn linux_maps(&self, exec_path: &str) -> String {
        use crate::fs::linux::Source;
        use crate::loader::{asset, asset_paths};
        use core::fmt::Write;
        // 地址范围和文件偏移取自程序头。
        // 主程序和解释器均已在装载时完成格式检查。
        let mut images = Vec::new();
        let mut path = Some(exec_path);
        for base in [PIE_BASE, INTERP_BASE] {
            let Some(name) = path.take() else {
                break;
            };
            let Some(bytes) = asset(name) else {
                break;
            };
            if bytes.len() < 64 {
                break;
            }
            let bias = if half(bytes, 16) == 3 { base } else { 0 };
            let off = word(bytes, 32);
            let Some(table) = bytes.get(off..off.saturating_add(half(bytes, 56) * PHENT)) else {
                break;
            };
            let ino = asset_paths()
                .position(|p| p == name)
                .map_or(0, |i| (1usize << 32) + i);
            for ph in table.chunks_exact(PHENT) {
                let pos = word(ph, 8);
                let count = word(ph, 32);
                match dword(ph, 0) {
                    1 if count > 0 => {
                        let address = bias + word(ph, 16);
                        images.push((
                            address & !(PAGE_SIZE - 1),
                            address + count,
                            pos & !(PAGE_SIZE - 1),
                            ino,
                            name,
                        ));
                    }
                    3 => {
                        path = bytes
                            .get(pos..pos.saturating_add(count))
                            .and_then(|b| b.strip_suffix(&[0]))
                            .and_then(|s| core::str::from_utf8(s).ok());
                    }
                    _ => {}
                }
            }
        }

        let mut keys: Vec<_> = self.anonymous_pages.keys().copied().collect();
        for area in &self.areas {
            keys.extend(
                area.data_frames
                    .keys()
                    .copied()
                    .filter(|vpn| vpn.0 < USER_ADDRESS_END / PAGE_SIZE),
            );
        }
        keys.sort_unstable();
        let mut out = String::new();
        let mut ranges: Vec<(usize, usize, [char; 4], usize, usize, usize, &str)> = Vec::new();
        for vpn in keys {
            let Some(pte) = self.page_table.translate(vpn).filter(|p| p.is_valid()) else {
                continue;
            };
            let addr = vpn.0 * PAGE_SIZE;
            let flags = pte.flags();
            let user = flags.contains(PTEFlags::U);
            let perms = [
                if user && pte.readable() && !self.write_only.contains(&vpn) {
                    'r'
                } else {
                    '-'
                },
                if user && flags.intersects(PTEFlags::W | PTEFlags::COW) {
                    'w'
                } else {
                    '-'
                },
                if user && pte.executable() { 'x' } else { '-' },
                if flags.contains(PTEFlags::SHARED) {
                    's'
                } else {
                    'p'
                },
            ];
            let (offset, dev, ino, name) = if let Some((file, pos)) = self.file_pages.get(&vpn) {
                match file.linux().map(|f| &f.source) {
                    Some(Source::Asset(index, _)) => (
                        *pos,
                        2,
                        (1usize << 32) + *index,
                        asset_paths().nth(*index).unwrap_or(""),
                    ),
                    Some(Source::Disk { inode, .. }) => (*pos, 1, *inode as usize + 1, ""),
                    _ => (*pos, 0, 0, ""),
                }
            } else if let Some(&(start, _, offset, ino, name)) = images
                .iter()
                .find(|(a, b, _, _, _)| *a <= addr && addr < *b)
            {
                (offset + addr - start, 2, ino, name)
            } else if (STACK_TOP - MAX_STACK..STACK_TOP).contains(&addr) {
                (0, 0, 0, "[stack]")
            } else if self
                .areas
                .iter()
                .any(|area| area.data_frames.contains_key(&vpn))
            {
                (0, 0, 0, "[heap]")
            } else {
                (0, 0, 0, "")
            };
            if let Some((start, end, prev, off, d, i, n)) = ranges.last_mut() {
                if *end == addr
                    && *prev == perms
                    && *d == dev
                    && *i == ino
                    && *n == name
                    && (dev == 0 || *off + addr - *start == offset)
                {
                    *end += PAGE_SIZE;
                    continue;
                }
            }
            ranges.push((addr, addr + PAGE_SIZE, perms, offset, dev, ino, name));
        }
        for (start, end, [r, w, x, p], off, dev, ino, name) in ranges {
            let _ = writeln!(
                out,
                "{start:08x}-{end:08x} {r}{w}{x}{p} {off:08x} 00:{dev:02x} {ino} {name}"
            );
        }
        out
    }
}
