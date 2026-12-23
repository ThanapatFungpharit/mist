//! The call graph and its cycles (CALLS.md §2).

use indexmap::{IndexMap, IndexSet};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::graph::components;
use crate::intern::Name;
use crate::ir::{Function, Instr, Program};

/// Who calls whom, by name. The entry function's name is empty here: a
/// program may have a function `main` of its own.
pub struct CallGraph {
    /// The functions each function calls, in order, without repeats.
    pub edges: IndexMap<Name, Vec<Name>>,
    /// The functions on a cycle, including one that calls itself.
    pub recursive: FxHashSet<Name>,
    /// Callees before their callers (within a cycle, in any order), without
    /// the entry function.
    pub postorder: Vec<Name>,
    /// Each function's strongly connected component.
    component: FxHashMap<Name, usize>,
}

impl CallGraph {
    pub fn new(program: &Program) -> CallGraph {
        let edges: IndexMap<Name, Vec<Name>> = ([(Name::default(), &program.main)].into_iter())
            .chain(program.functions.iter().map(|(name, f)| (*name, f)))
            .map(|(name, f)| (name, callees(f)))
            .collect();
        let successors: Vec<Vec<usize>> = (edges.values())
            .map(|called| {
                let number = |name| edges.get_index_of(name).expect("a function");
                called.iter().map(number).collect()
            })
            .collect();
        let mut graph = CallGraph {
            recursive: FxHashSet::default(),
            postorder: Vec::new(),
            component: FxHashMap::default(),
            edges,
        };
        for (k, members) in components(&successors).into_iter().enumerate() {
            for n in &members {
                let (name, called) = graph.edges.get_index(*n).expect("a function");
                if members.len() > 1 || called.contains(name) {
                    graph.recursive.insert(*name);
                }
                graph.component.insert(*name, k);
                if !name.is_empty() {
                    graph.postorder.push(*name);
                }
            }
        }
        graph
    }

    /// Whether `a` can call `b` and `b` can call `a`, through any others.
    pub fn is_same_cycle(&self, a: Name, b: Name) -> bool {
        self.recursive.contains(&a) && self.component.get(&a) == self.component.get(&b)
    }
}

/// The functions that `f` calls, in order, without repeats.
fn callees(f: &Function) -> Vec<Name> {
    let called: IndexSet<Name> = (f.instrs())
        .filter_map(|i| match i {
            Instr::Call { function, .. } => Some(*function),
            _ => None,
        })
        .collect();
    called.into_iter().collect()
}
