import os;

pub fn open(data: List[os.Byte]) ~> HostHandle;
pub fn read(handle: HostHandle) ~> HandleResult[List[os.Byte]];
pub fn close(handle: HostHandle) ~> HandleResult[Unit];
pub fn tick() ~> Int;
