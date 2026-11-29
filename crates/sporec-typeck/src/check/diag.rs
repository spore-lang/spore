use super::*;

impl Checker {
    pub(super) fn with_item_span(&mut self, item: &Item, check: impl FnOnce(&mut Self)) {
        let first_error = self.errors.len();
        check(self);
        if let Some(span) = item.span() {
            for error in &mut self.errors[first_error..] {
                error.span.get_or_insert(span);
            }
        }
    }

    pub(super) fn err(&mut self, code: ErrorCode, message: String) {
        self.errors.push(TypeError::new(code, message));
    }

    pub(super) fn err_at(&mut self, code: ErrorCode, message: String, span: Span) {
        self.errors.push(TypeError::with_span(code, message, span));
    }
}
