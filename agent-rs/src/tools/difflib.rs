//! Python's `difflib.get_close_matches` (SequenceMatcher.ratio, no isjunk), for open_app's last
//! try. Same algorithm, so the same scores and the same tie-breaks.

use std::collections::{HashMap, HashSet};

struct Matcher {
    a: Vec<char>,
    b: Vec<char>,
    b2j: HashMap<char, Vec<usize>>,
}

impl Matcher {
    fn new(a: &str, b: &str) -> Matcher {
        let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
        let mut b2j: HashMap<char, Vec<usize>> = HashMap::new();
        for (j, &c) in b.iter().enumerate() {
            b2j.entry(c).or_default().push(j);
        }
        // autojunk: in a long b, an element in more than 1% of it is "popular" and left out
        let n = b.len();
        if n >= 200 {
            let ntest = n / 100 + 1;
            let popular: HashSet<char> = b2j.iter().filter(|(_, v)| v.len() > ntest).map(|(&c, _)| c).collect();
            for c in popular {
                b2j.remove(&c);
            }
        }
        Matcher { a, b, b2j }
    }

    fn longest(&self, alo: usize, ahi: usize, blo: usize, bhi: usize) -> (usize, usize, usize) {
        let (mut besti, mut bestj, mut bestsize) = (alo, blo, 0usize);
        let mut j2len: HashMap<usize, usize> = HashMap::new();
        for i in alo..ahi {
            let mut newj2len: HashMap<usize, usize> = HashMap::new();
            if let Some(js) = self.b2j.get(&self.a[i]) {
                for &j in js {
                    if j < blo {
                        continue;
                    }
                    if j >= bhi {
                        break;
                    }
                    let k = if j == 0 { 0 } else { j2len.get(&(j - 1)).copied().unwrap_or(0) } + 1;
                    newj2len.insert(j, k);
                    if k > bestsize {
                        (besti, bestj, bestsize) = (i + 1 - k, j + 1 - k, k);
                    }
                }
            }
            j2len = newj2len;
        }
        // no junk, so only popular elements stop the scan above: extend over them
        while besti > alo && bestj > blo && self.a[besti - 1] == self.b[bestj - 1] {
            besti -= 1;
            bestj -= 1;
            bestsize += 1;
        }
        while besti + bestsize < ahi && bestj + bestsize < bhi && self.a[besti + bestsize] == self.b[bestj + bestsize] {
            bestsize += 1;
        }
        (besti, bestj, bestsize)
    }

    fn matches(&self) -> usize {
        let mut queue = vec![(0, self.a.len(), 0, self.b.len())];
        let mut total = 0;
        while let Some((alo, ahi, blo, bhi)) = queue.pop() {
            let (i, j, k) = self.longest(alo, ahi, blo, bhi);
            if k > 0 {
                total += k;
                if alo < i && blo < j {
                    queue.push((alo, i, blo, j));
                }
                if i + k < ahi && j + k < bhi {
                    queue.push((i + k, ahi, j + k, bhi));
                }
            }
        }
        total
    }

    fn ratio(&self) -> f64 {
        let len = self.a.len() + self.b.len();
        if len == 0 { 1.0 } else { 2.0 * self.matches() as f64 / len as f64 }
    }
}

#[cfg(test)]
fn ratio(a: &str, b: &str) -> f64 {
    Matcher::new(a, b).ratio()
}

/// `get_close_matches(word, possibilities, n=1, cutoff)`: the best match at or above the cutoff,
/// ties to the larger string (heapq.nlargest over (score, x)).
pub fn close_match<'a>(word: &str, possibilities: &'a [String], cutoff: f64) -> Option<&'a String> {
    possibilities.iter()
        .map(|x| (Matcher::new(x, word).ratio(), x))
        .filter(|(r, _)| *r >= cutoff)
        .max_by(|p, q| p.0.partial_cmp(&q.0).unwrap().then_with(|| p.1.cmp(q.1)))
        .map(|(_, x)| x)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Values from CPython 3.12: SequenceMatcher(None, a, b).ratio()
    #[test]
    fn ratios_like_python() {
        let cases = [
            ("spotify", "spotfy", 0.9230769230769231),
            ("discord", "discrod", 0.8571428571428571),
            ("visual studio code", "vsual studo", 0.7586206896551724),
            ("abcd", "bcda", 0.75),
            ("notepad++", "notpad", 0.8),
            ("calculator", "calc", 0.5714285714285714),
            ("", "", 1.0),
        ];
        for (a, b, want) in cases {
            assert!((ratio(a, b) - want).abs() < 1e-12, "{a} / {b}: {} vs {want}", ratio(a, b));
        }
    }

    #[test]
    fn close_matches_like_python() {
        let names: Vec<String> = ["spotify", "discord", "steam", "microsoft edge"].iter().map(|s| s.to_string()).collect();
        assert_eq!(close_match("spotfy", &names, 0.6).map(String::as_str), Some("spotify"));
        assert_eq!(close_match("discrod", &names, 0.6).map(String::as_str), Some("discord"));
        assert_eq!(close_match("photoshop", &names, 0.6), None);
    }
}
