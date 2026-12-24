//! Graphs whose nodes are the numbers below some size.

/// The strongly connected components of a graph, by Tarjan's algorithm: each
/// after every component it can reach. In a component, the nodes come in the
/// reverse of the order they were found, so the one entered first is last.
/// `successors[n]` lists where `n` goes; nodes are entered in order.
///
/// It keeps its own stack: a chain of nodes can be any length.
pub fn components(successors: &[Vec<usize>]) -> Vec<Vec<usize>> {
    const NEW: usize = usize::MAX;
    let size = successors.len();
    let mut index = vec![NEW; size];
    let mut low = vec![0; size];
    let mut on_stack = vec![false; size];
    let mut stack = Vec::new();
    let mut found = Vec::new();
    let mut count = 0;
    let mut work: Vec<(usize, usize)> = Vec::new();
    for root in 0..size {
        if index[root] != NEW {
            continue;
        }
        work.push((root, 0));
        while let Some((v, next)) = work.pop() {
            if next == 0 {
                index[v] = count;
                low[v] = count;
                count += 1;
                stack.push(v);
                on_stack[v] = true;
            } else {
                // Back from the successor before.
                let w = successors[v][next - 1];
                if on_stack[w] {
                    low[v] = low[v].min(low[w]);
                }
            }
            let mut entered = false;
            for (k, &w) in successors[v].iter().enumerate().skip(next) {
                if index[w] == NEW {
                    work.push((v, k + 1));
                    work.push((w, 0));
                    entered = true;
                    break;
                }
                if on_stack[w] {
                    low[v] = low[v].min(index[w]);
                }
            }
            if !entered && low[v] == index[v] {
                let mut component = Vec::new();
                loop {
                    let w = stack.pop().expect("v is on the stack");
                    on_stack[w] = false;
                    component.push(w);
                    if w == v {
                        break;
                    }
                }
                found.push(component);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn components_come_callees_first() {
        // 0 → 1 ⇄ 2, 2 → 3, and 4 on its own cycle.
        let graph = vec![vec![1], vec![2], vec![1, 3], vec![], vec![4]];
        assert_eq!(components(&graph), [vec![3], vec![2, 1], vec![0], vec![4]]);
    }

    #[test]
    fn a_long_chain_takes_no_stack() {
        let size = 200_000;
        let graph: Vec<Vec<usize>> = (0..size)
            .map(|n| if n + 1 < size { vec![n + 1] } else { vec![0] })
            .collect();
        assert_eq!(components(&graph).len(), 1);
    }
}
