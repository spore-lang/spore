//! Runtime demand for checked code. Safety prerequisites have their own
//! roots in the value-flow graph, including proofs with no runtime reads.
use super::*;

mod demand;
pub use demand::Layout;

impl Checker {
    pub(super) fn quantities(&mut self) -> Result<()> {
        for q in self.bases.keys() {
            let ty = self.generic_view(q, &self.headers[q].generics);
            let decl = &self.world.defs[q];
            if decl.item.kind == Kind::Case {
                self.report
                    .image
                    .case_families
                    .insert(q.clone(), decl.scope.clone());
            }
            let mut fields = BTreeMap::new();
            for (n, k, view) in self.fields(&ty) {
                if self.world.defs[&k].item.erased {
                    // Keep the declaration's dependencies, never a runtime slot.
                    if let Some(field) = self.headers[&k].ty(false) {
                        self.report
                            .image
                            .erased_field_types
                            .entry(q.clone())
                            .or_default()
                            .push(field);
                    }
                } else if let Some(field) = self.headers[&k].ty(false) {
                    let owner = world::outer(&k);
                    let mut sub = self.member_subst(owner, &view);
                    sub.insert(format!("{owner}#Self"), ty.clone());
                    fields.insert(n, field.sub(&sub));
                }
            }
            self.report.image.field_types.insert(q.clone(), fields);
        }
        // An erased existential may never become a runtime discriminator.
        // Check every definition, before restricting the run to one entry.
        if !self.erased_indices.is_empty() {
            let exports = demand::exports(&self.report.image);
            for key in &exports.indices {
                if let Some(&(file, span)) = self.erased_indices.get(key) {
                    return Err(error(
                        span,
                        "erased_read",
                        "an opened case would expose an erased index",
                    )
                    .at(file));
                }
            }
        }
        Ok(())
    }
}

impl Checker {
    /// Specialization still passes ordinary implicit operands. Recheck
    /// inferred indices here because they have no source expression at
    /// which the normal lexical use check could have run.
    pub(super) fn quantity_inputs(
        &self,
        env: &Env,
        ps: &[Slot],
        args: &mut [T],
        span: Span,
    ) -> Result<()> {
        for (p, a) in ps.iter().zip(args) {
            if p.erased || p.ty.is("Purity") {
                *a = a.argument(false, true);
            } else if !env.static_position && !p.upper && self.reads_erased(env, a) {
                return Err(error(
                    span,
                    "erased_read",
                    "an ordinary implicit argument reads an erased input",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn reads_erased(&self, env: &Env, t: &T) -> bool {
        if self.erased_reads.contains(t) {
            return true;
        }
        match &**t {
            Local(n) => env.erased.contains(n),
            Nominal(..)
            | Universe(_)
            | Pi(..)
            | Forall(..)
            | Sigma(..)
            | Predicate(..)
            | Witness(..)
            | Argument {
                erased: true,
                execute: false,
                ..
            } => false,
            Record(_, fields) => fields.iter().any(|(_, x)| self.reads_erased(env, x)),
            Lambda(_, b) => self.reads_erased(env, b),
            _ => t.any_child(|child| self.reads_erased(env, child)),
        }
    }
}
