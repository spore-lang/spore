import os;

pub fn next_command() ~> List[Str];
pub fn report(status: Int, stdout: List[os.Byte], stderr: List[os.Byte]) ~> Unit;

# A key identifies a job inside this host instance. Only the driver keeps tickets.
pub fn capture(tool: Str, args: List[Str], input: List[os.Byte]) ~> Int;
pub fn sum_squares(input: List[os.Byte]) ~> Int;

# wait_any or a losing cancellation selects one settled reply until finish.
pub fn wait_any() ~> Int;
pub fn cancel(key: Int) ~> Bool;
pub fn denied() ~> Bool;
pub fn available() ~> Bool;
pub fn started() ~> Bool;
pub fn result() ~> Int;
pub fn written() ~> Bool;
pub fn bytes(stderr: Bool) ~> List[os.Byte];
pub fn truncated(stderr: Bool) ~> Bool;
pub fn eof(stderr: Bool) ~> Bool;
pub fn finish() ~> Unit;
