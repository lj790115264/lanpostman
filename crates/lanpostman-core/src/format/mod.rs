//! 文件格式相关的纯规则。解析与输出在 LP1-02 / LP1-03 实现。

pub mod emit;
pub mod names;
pub mod parse;

#[cfg(test)]
mod golden;
#[cfg(test)]
mod property;
