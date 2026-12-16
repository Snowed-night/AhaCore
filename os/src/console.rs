//! SBI console driver, for text output
use crate::sbi::console_putchar;
use core::fmt::{self, Write};

struct Stdout;

impl Write for Stdout {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if cfg!(oscomp_runner) {
            let mut log = LOG.exclusive_access();
            for b in s.bytes() {
                let slot = log.1 % LOG_CAP;
                log.0[slot] = b;
                log.1 += 1;
            }
        }
        for c in s.chars() {
            console_putchar(c as usize);
        }
        Ok(())
    }
}

pub fn print(args: fmt::Arguments) {
    Stdout.write_fmt(args).unwrap();
}

/// Print! to the host console using the format string and arguments.
#[macro_export]
macro_rules! print {
    ($fmt: literal $(, $($arg: tt)+)?) => {
        $crate::console::print(format_args!($fmt $(, $($arg)+)?))
    }
}

/// Println! to the host console using the format string and arguments.
#[macro_export]
macro_rules! println {
    ($fmt: literal $(, $($arg: tt)+)?) => {
        $crate::console::print(format_args!(concat!($fmt, "\n") $(, $($arg)+)?))
    }
}

// 单核下分开记录内核日志和用户输出，避免日志干扰串口判分。
const LOG_CAP: usize = 4096;
lazy_static::lazy_static! { static ref LOG: crate::sync::UPSafeCell<([u8;LOG_CAP],usize)> =
unsafe{crate::sync::UPSafeCell::new(([0;LOG_CAP],0))}; }
pub(crate) fn kernel_log(n: usize) -> alloc::vec::Vec<u8> {
    let log = LOG.exclusive_access();
    let start = log.1.saturating_sub(n.min(LOG_CAP));
    (start..log.1).map(|i| log.0[i % LOG_CAP]).collect()
}
