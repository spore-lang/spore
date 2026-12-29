//! Private wire format shared by the project packer and its same-build WebAssembly
//! runtime. Each function has its own instruction array and local branch targets.
use super::{Api, Data, Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct Image {
    pub data: Data,
    pub functions: Vec<Vec<Op>>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Op {
    Call(Api, [u32; 3], Option<usize>),
    Jump(usize),
}
