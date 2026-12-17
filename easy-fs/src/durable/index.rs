//! 保留 28 个直接槽和一级索引，原二级索引可作为三级索引的第一个子树。
use super::{get, put, Changes, DurableFs, Inode, IoError, BLOCK_SZ, DIRECT, POINTERS};

const DOUBLE_START: usize = DIRECT + POINTERS;
const OLD_BLOCKS: usize = DOUBLE_START + POINTERS * POINTERS;
const MAX_BLOCKS: usize = DOUBLE_START + POINTERS * POINTERS * POINTERS;
pub(super) const MAX_SIZE: usize = MAX_BLOCKS * BLOCK_SZ;

impl Inode {
    // 返回槽号、索引深度及该槽的第一个逻辑块号。
    fn position(&self, index: usize) -> (usize, u32, usize) {
        if index < DIRECT {
            (index, 0, index)
        } else if index < DOUBLE_START {
            (DIRECT, 1, DIRECT)
        } else {
            (DIRECT + 1, if self.triple { 3 } else { 2 }, DOUBLE_START)
        }
    }
}

impl DurableFs {
    fn check_data(&self, id: u32) -> Result<(), IoError> {
        if id != 0 && !(self.layout.data_start..self.layout.end).contains(&id) {
            return Err(IoError::Invalid);
        }
        Ok(())
    }

    // 返回物理块号和下一段的逻辑块号。零指针覆盖的整棵子树都是空洞。
    fn mapping(&self, view: &Changes, node: &Inode, index: usize) -> Result<(u32, usize), IoError> {
        if index >= MAX_BLOCKS {
            return Err(IoError::Invalid);
        }
        if !node.triple && index >= OLD_BLOCKS {
            return Ok((0, MAX_BLOCKS));
        }
        let (slot, mut depth, mut base) = node.position(index);
        let mut id = node.blocks[slot];
        loop {
            self.check_data(id)?;
            if id == 0 || depth == 0 {
                return Ok((id, base + POINTERS.pow(depth)));
            }
            depth -= 1;
            let span = POINTERS.pow(depth);
            let child = (index - base) / span;
            id = get(&self.read_block(view, id)?, child * 4);
            base += child * span;
        }
    }

    pub(super) fn data_id(
        &self,
        view: &Changes,
        node: &Inode,
        index: usize,
    ) -> Result<u32, IoError> {
        Ok(self.mapping(view, node, index)?.0)
    }

    pub(super) fn ensure_data(
        &self,
        change: &mut Changes,
        node: &mut Inode,
        index: usize,
    ) -> Result<u32, IoError> {
        if !node.triple && index >= OLD_BLOCKS {
            // 同一事务内提升根节点，不复制或重排旧数据块。
            let old = node.blocks[DIRECT + 1];
            let root = self.alloc_data(change)?;
            if old != 0 {
                let mut pointers = [0; BLOCK_SZ];
                put(&mut pointers, 0, old);
                self.stage(change, root, pointers)?;
            }
            node.blocks[DIRECT + 1] = root;
            node.triple = true;
        }
        let (slot, depth, base) = node.position(index);
        if node.blocks[slot] == 0 {
            node.blocks[slot] = self.alloc_data(change)?;
        }
        let mut id = node.blocks[slot];
        self.check_data(id)?;
        for level in (0..depth).rev() {
            let pos = (index - base) / POINTERS.pow(level) % POINTERS * 4;
            let mut table = self.read_block(change, id)?;
            let mut child = get(&table, pos);
            if child == 0 {
                child = self.alloc_data(change)?;
                put(&mut table, pos, child);
                self.stage(change, id, table)?;
            }
            self.check_data(child)?;
            id = child;
        }
        Ok(id)
    }

    // 扩展前只清理原文件末块中即将重新可见的部分，空洞本身不分配。
    pub(super) fn zero_tail(&self, change: &mut Changes, node: &Inode) -> Result<(), IoError> {
        let start = node.size % BLOCK_SZ;
        if start != 0 {
            let id = self.data_id(change, node, node.size / BLOCK_SZ)?;
            if id != 0 {
                let mut block = self.read_block(change, id)?;
                block[start..].fill(0);
                self.stage(change, id, block)?;
            }
        }
        Ok(())
    }

    // 从右向左回收一棵子树。end、keep 和返回值以该子树的起点为基准。
    // 每批至多处理一个非空叶表，跳过空子树。为各级索引、降级和 inode 留出日志槽。
    fn trim_tree(
        &self,
        change: &mut Changes,
        id: &mut u32,
        depth: u32,
        end: usize,
        keep: usize,
    ) -> Result<usize, IoError> {
        if *id == 0 {
            return Ok(keep);
        }
        self.check_data(*id)?;
        if depth == 0 {
            self.free_data(change, *id)?;
            *id = 0;
            return Ok(0);
        }
        let mut table = self.read_block(change, *id)?;
        let span = POINTERS.pow(depth - 1);
        let mut cursor = end;
        let mut changed = false;
        while cursor > keep && change.remaining() > 6 {
            let i = (cursor - 1) / span;
            let base = i * span;
            let mut child = get(&table, i * 4);
            if child == 0 {
                cursor = base.max(keep);
                continue;
            }
            cursor = base
                + self.trim_tree(
                    change,
                    &mut child,
                    depth - 1,
                    cursor - base,
                    keep.saturating_sub(base),
                )?;
            if child == 0 {
                put(&mut table, i * 4, 0);
                changed = true;
            }
            if depth > 1 {
                break;
            }
        }
        if cursor == 0 || table.iter().all(|&byte| byte == 0) {
            self.free_data(change, *id)?;
            *id = 0;
            cursor = keep;
        } else if changed {
            self.stage(change, *id, table)?;
        }
        Ok(cursor)
    }

    pub(super) fn resize_inode(
        &self,
        change: &mut Changes,
        node: &mut Inode,
        size: usize,
    ) -> Result<(), IoError> {
        if size > node.size {
            self.zero_tail(change, node)?;
            node.size = size;
            return Ok(());
        }
        let keep = size.div_ceil(BLOCK_SZ);
        let mut end = node.size.div_ceil(BLOCK_SZ);
        if !node.triple {
            // 文件可能只扩展了逻辑长度，尚未提升索引。
            end = end.min(OLD_BLOCKS).max(keep);
        }
        while end > keep && change.remaining() > 6 {
            let (slot, depth, base) = node.position(end - 1);
            let root = &mut node.blocks[slot];
            let had_table = depth > 0 && *root != 0;
            end = base
                + self.trim_tree(change, root, depth, end - base, keep.saturating_sub(base))?;
            if had_table {
                break;
            }
        }
        if node.triple && (end <= OLD_BLOCKS || node.blocks[DIRECT + 1] == 0) {
            let root = node.blocks[DIRECT + 1];
            if root != 0 {
                node.blocks[DIRECT + 1] = get(&self.read_block(change, root)?, 0);
                self.free_data(change, root)?;
            }
            node.triple = false;
        }
        node.size = if end == keep { size } else { end * BLOCK_SZ };
        Ok(())
    }
}

impl DurableFs {
    /// 从 offset 起查找数据或空洞。文件末尾为隐式空洞，起点越过末尾则无结果。
    pub fn seek_extent(
        &self,
        id: u32,
        offset: usize,
        data: bool,
    ) -> Result<Option<usize>, IoError> {
        self.read_view(|view| {
            let node = self.inode(view, id)?;
            if node.kind != super::REGULAR {
                return Err(IoError::Invalid);
            }
            if offset >= node.size {
                return Ok(None);
            }
            let mut pos = offset;
            while pos < node.size {
                let (block, next) = self.mapping(view, &node, pos / BLOCK_SZ)?;
                if (block != 0) == data {
                    return Ok(Some(pos));
                }
                pos = next * BLOCK_SZ;
            }
            Ok((!data).then_some(node.size))
        })
    }

    fn count_tree(&self, view: &Changes, id: u32, depth: u32) -> Result<usize, IoError> {
        if id == 0 {
            return Ok(0);
        }
        self.check_data(id)?;
        let mut count = 1;
        if depth != 0 {
            let table = self.read_block(view, id)?;
            for i in 0..POINTERS {
                count += self.count_tree(view, get(&table, i * 4), depth - 1)?;
            }
        }
        Ok(count)
    }

    /// 返回 inode 实际占用的数据块和索引块总数。空洞不计入 st_blocks。
    pub fn allocated_blocks(&self, id: u32) -> Result<usize, IoError> {
        self.read_view(|view| {
            let node = self.inode(view, id)?;
            let mut blocks = 0;
            for &direct in &node.blocks[..DIRECT] {
                blocks += self.count_tree(view, direct, 0)?;
            }
            blocks += self.count_tree(view, node.blocks[DIRECT], 1)?;
            let depth = if node.triple { 3 } else { 2 };
            blocks += self.count_tree(view, node.blocks[DIRECT + 1], depth)?;
            Ok(blocks)
        })
    }
}
