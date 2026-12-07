use crate::{DurableFs, IoError, BLOCK_SZ};

/// 一个打开文件的顺序读取记录。共享文件偏移的描述符也共享此记录。
#[derive(Default)]
pub struct ReadAhead {
    previous_end: Option<usize>,
}

impl ReadAhead {
    /// 返回本次请求的数据。连续读到另一个逻辑块时，同步预取下一块。
    pub fn read_at(
        &mut self,
        fs: &DurableFs,
        inode: u32,
        offset: usize,
        dst: &mut [u8],
    ) -> Result<usize, IoError> {
        let count = fs.read_at(inode, offset, dst)?;
        if count == 0 {
            return Ok(0);
        }
        let end = offset + count;
        let previous_end = self.previous_end.replace(end);
        let last_block = (end - 1) / BLOCK_SZ;
        // 只有本次读取跨块，或紧接着上一次读取进入新块，才有顺序访问的依据。
        let crossed = offset / BLOCK_SZ != last_block
            || (previous_end == Some(offset) && offset % BLOCK_SZ == 0);
        if crossed && count == dst.len() {
            if let Some(next_offset) = (last_block + 1).checked_mul(BLOCK_SZ) {
                // 用文件偏移走正常索引与缓存。EOF 不发数据块请求，预读失败留待实际读取重试。
                let _ = fs.read_at(inode, next_offset, &mut [0]);
            }
        }
        Ok(count)
    }
}
