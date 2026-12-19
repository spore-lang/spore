use super::{
    BigInt, Node, Result, Runtime, Value,
    task::{Executor, Step, TaskValue},
};
use std::rc::Rc;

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
        let item = self.required("Item")?;
        let label = match &*item.0 {
            Node::Type(label) => *label,
            _ => "_",
        };
        Ok(Self::list(
            format!("List[{label}].Empty"),
            format!("List[{label}].Item"),
            values.into_iter(),
        ))
    }
    fn ticket(id: BigInt, request: Self) -> Self {
        Self(Rc::new(Node::Ticket { id, request }))
    }
    fn ticket_id(&self) -> Result<&BigInt> {
        match &*self.0 {
            Node::Ticket { id, .. } => Ok(id),
            _ => Err("expected an executor-issued ticket".into()),
        }
    }
}

impl Runtime {
    // Store cells outside the Rc graph: a closure can capture a reference
    // to a cell which subsequently stores that same closure.
    pub fn allocate(&mut self, initial: Value) -> Value {
        let slot = self.heap.len();
        self.heap.push(initial);
        Value(Rc::new(Node::Reference(slot)))
    }
    pub fn cell(&mut self, reference: &Value) -> Result<&mut Value> {
        let Node::Reference(i) = &*reference.0 else {
            return Err("invalid reference".into());
        };
        self.heap
            .get_mut(*i)
            .ok_or_else(|| "invalid reference".into())
    }
    pub fn run_task(&mut self, driver: Value, root: Value) -> Result<Value> {
        let mut executor = Executor::new(driver, root);
        loop {
            match executor.advance(&mut self.next_ticket)? {
                Step::Done(value) => return Ok(value),
                Step::Call(function, args, after) => {
                    let reply = self.call(function, args)?;
                    executor.returned(after, reply)?;
                }
            }
        }
    }
}
