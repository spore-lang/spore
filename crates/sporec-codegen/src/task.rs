use super::*;
use num_bigint::BigInt;
use spore_rt::task::{Executor, Step, TaskValue};

impl TaskValue for Value {
    fn unit() -> Self {
        Self::unit()
    }
    fn tag(&self) -> Option<&str> {
        self.tag()
    }
    fn required(&self, name: &str) -> Result<Self> {
        self.required(name)
    }
    fn items(&self) -> Result<Vec<Self>> {
        self.items()
    }
    fn results(&self, values: Vec<Self>) -> Result<Self> {
        let ty = self
            .required("Item")?
            .reflect()
            .ok_or("missing item type")?;
        Ok(Self::list(ty, values.into_iter()))
    }
    fn ticket(id: BigInt, request: Self) -> Self {
        Data::Ticket { id, request }.into()
    }
    fn ticket_id(&self) -> Result<&BigInt> {
        match &**self {
            Data::Ticket { id, .. } => Ok(id),
            _ => Err("expected an executor-issued ticket".into()),
        }
    }
}

impl Machine<'_> {
    pub(super) fn run_task(&mut self, driver: Value, root: Value) -> Result<Control> {
        self.advance_task(Box::new(Executor::new(driver, root)))
    }

    pub(super) fn advance_task(&mut self, mut executor: Box<Executor<Value>>) -> Result<Control> {
        match executor.advance(&mut self.next_ticket)? {
            Step::Done(value) => Ok(Return(value)),
            Step::Call(function, args, after) => {
                self.stack.push(Frame::Task(executor, after));
                Ok(Apply(function, args, Convention::default()))
            }
        }
    }
}
