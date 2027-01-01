//! Training the sign and drawn-shape MLPs in Rust, as Kazuhito00's notebooks do with Keras:
//! dropout before each hidden layer, ReLU, softmax cross-entropy, Adam (lr 1e-3), batch 128,
//! 75/25 split, early stopping on validation loss (patience 20), at most 1000 epochs.
//!
//! Data: Kazuhito00's CSV layout (class id, then the features) plus a label file, one label per
//! line, line n = class n.

use std::path::Path;

use anyhow::{bail, Context};

use crate::classify::{softmax, Layer, Mlp};

/// xorshift64*: deterministic, no dependency.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.max(1))
    }
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    pub fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            v.swap(i, (self.next() % (i as u64 + 1)) as usize);
        }
    }
}

pub struct Data {
    pub labels: Vec<String>,
    pub x: Vec<Vec<f32>>,
    pub y: Vec<usize>,
}

pub fn read_labels(path: &Path) -> anyhow::Result<Vec<String>> {
    let s = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(s.trim_start_matches('\u{feff}').lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
}

pub fn read_csv(csv: &Path, labels: &Path, width: usize) -> anyhow::Result<Data> {
    let labels = read_labels(labels)?;
    let s = std::fs::read_to_string(csv).with_context(|| format!("reading {}", csv.display()))?;
    let (mut x, mut y) = (Vec::new(), Vec::new());
    for (n, line) in s.lines().enumerate() {
        let f: Vec<&str> = line.trim().split(',').collect();
        if f.len() < width + 1 {
            continue;
        }
        let c: usize = f[0].trim().parse().with_context(|| format!("{}:{}", csv.display(), n + 1))?;
        if c >= labels.len() {
            bail!("{}:{}: class {c} has no label", csv.display(), n + 1);
        }
        x.push(f[1..=width].iter().map(|v| v.trim().parse::<f32>()).collect::<Result<Vec<_>, _>>()?);
        y.push(c);
    }
    Ok(Data { labels, x, y })
}

pub fn append_sample(csv: &Path, class: usize, features: &[f32]) -> anyhow::Result<()> {
    use std::io::Write;
    if let Some(d) = csv.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(csv)?;
    let row: Vec<String> = std::iter::once(class.to_string()).chain(features.iter().map(|v| format!("{v}"))).collect();
    writeln!(f, "{}", row.join(","))?;
    Ok(())
}

pub struct Spec {
    pub hidden: Vec<usize>,
    /// dropout before each layer (input of layer i); the last layer usually 0
    pub dropout: Vec<f32>,
    pub max_epochs: usize,
    pub patience: usize,
    pub seed: u64,
}

impl Spec {
    /// Kazuhito00's keypoint classifier: 42 → drop .2 → 20 → drop .4 → 10 → N.
    pub fn sign() -> Spec {
        Spec { hidden: vec![20, 10], dropout: vec![0.2, 0.4, 0.0], max_epochs: 1000, patience: 20, seed: 7 }
    }
    /// Kazuhito00's point-history classifier: 32 → drop .2 → 24 → drop .5 → 10 → N.
    pub fn motion() -> Spec {
        Spec { hidden: vec![24, 10], dropout: vec![0.2, 0.5, 0.0], max_epochs: 1000, patience: 20, seed: 7 }
    }
}

struct Adam {
    m: Vec<f32>,
    v: Vec<f32>,
    t: i32,
}

impl Adam {
    fn new(n: usize) -> Adam {
        Adam { m: vec![0.0; n], v: vec![0.0; n], t: 0 }
    }
    fn step(&mut self, p: &mut [f32], g: &[f32], lr: f32) {
        const B1: f32 = 0.9;
        const B2: f32 = 0.999;
        self.t += 1;
        let (c1, c2) = (1.0 - B1.powi(self.t), 1.0 - B2.powi(self.t));
        for i in 0..p.len() {
            self.m[i] = B1 * self.m[i] + (1.0 - B1) * g[i];
            self.v[i] = B2 * self.v[i] + (1.0 - B2) * g[i] * g[i];
            p[i] -= lr * (self.m[i] / c1) / ((self.v[i] / c2).sqrt() + 1e-7);
        }
    }
}

fn loss_and_acc(m: &Mlp, x: &[Vec<f32>], y: &[usize]) -> (f32, f32) {
    let (mut loss, mut ok) = (0.0, 0usize);
    for (xi, &yi) in x.iter().zip(y) {
        let p = m.predict(xi);
        loss -= p[yi].max(1e-7).ln();
        ok += (p.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap().0 == yi) as usize;
    }
    (loss / x.len().max(1) as f32, ok as f32 / x.len().max(1) as f32)
}

pub struct Report {
    pub epochs: usize,
    pub val_loss: f32,
    pub val_acc: f32,
    pub train: usize,
    pub val: usize,
}

pub fn train(d: &Data, spec: &Spec) -> anyhow::Result<(Mlp, Report)> {
    if d.x.is_empty() {
        bail!("no samples");
    }
    let n_in = d.x[0].len();
    let n_out = d.labels.len();
    let mut rng = Rng::new(spec.seed);
    // split 75/25, shuffled
    let mut idx: Vec<usize> = (0..d.x.len()).collect();
    rng.shuffle(&mut idx);
    let cut = (idx.len() * 3 / 4).max(1).min(idx.len() - (idx.len() > 1) as usize);
    let (tr, va) = idx.split_at(cut);
    let vx: Vec<Vec<f32>> = va.iter().map(|&i| d.x[i].clone()).collect();
    let vy: Vec<usize> = va.iter().map(|&i| d.y[i]).collect();
    // Glorot-uniform weights, zero biases (Keras' defaults)
    let sizes: Vec<usize> = std::iter::once(n_in).chain(spec.hidden.iter().cloned()).chain(std::iter::once(n_out)).collect();
    let mut layers: Vec<Layer> = sizes
        .windows(2)
        .map(|s| {
            let lim = (6.0 / (s[0] + s[1]) as f32).sqrt();
            Layer { inputs: s[0], outputs: s[1], w: (0..s[0] * s[1]).map(|_| (rng.unit() * 2.0 - 1.0) * lim).collect(), b: vec![0.0; s[1]] }
        })
        .collect();
    let mut opt_w: Vec<Adam> = layers.iter().map(|l| Adam::new(l.w.len())).collect();
    let mut opt_b: Vec<Adam> = layers.iter().map(|l| Adam::new(l.b.len())).collect();
    let mut best = (f32::MAX, layers.clone(), 0usize);
    let mut order = tr.to_vec();
    let nl = layers.len();
    let mut epochs = 0;
    for epoch in 0..spec.max_epochs {
        epochs = epoch + 1;
        rng.shuffle(&mut order);
        for batch in order.chunks(128) {
            let mut gw: Vec<Vec<f32>> = layers.iter().map(|l| vec![0.0; l.w.len()]).collect();
            let mut gb: Vec<Vec<f32>> = layers.iter().map(|l| vec![0.0; l.b.len()]).collect();
            for &i in batch {
                // forward, keeping each layer's (dropped-out) input and pre-activation
                let mut ins: Vec<Vec<f32>> = Vec::with_capacity(nl);
                let mut masks: Vec<Vec<f32>> = Vec::with_capacity(nl);
                let mut zs: Vec<Vec<f32>> = Vec::with_capacity(nl);
                let mut a = d.x[i].clone();
                for (li, l) in layers.iter().enumerate() {
                    let p = spec.dropout.get(li).copied().unwrap_or(0.0);
                    let mask: Vec<f32> = a.iter().map(|_| if p > 0.0 && rng.unit() < p { 0.0 } else { 1.0 / (1.0 - p) }).collect();
                    a.iter_mut().zip(&mask).for_each(|(v, m)| *v *= m);
                    let mut z = Vec::new();
                    l.forward(&a, &mut z);
                    ins.push(a);
                    masks.push(mask);
                    a = if li + 1 < nl { z.iter().map(|v| v.max(0.0)).collect() } else { z.clone() };
                    zs.push(z);
                }
                softmax(&mut a);
                // backward
                let mut dz: Vec<f32> = a;
                dz[d.y[i]] -= 1.0;
                for li in (0..nl).rev() {
                    let l = &layers[li];
                    for o in 0..l.outputs {
                        gb[li][o] += dz[o];
                        let row = &mut gw[li][o * l.inputs..(o + 1) * l.inputs];
                        for (g, x) in row.iter_mut().zip(&ins[li]) {
                            *g += dz[o] * x;
                        }
                    }
                    if li == 0 {
                        break;
                    }
                    let mut da = vec![0.0f32; l.inputs];
                    for o in 0..l.outputs {
                        let row = &l.w[o * l.inputs..(o + 1) * l.inputs];
                        for (d, w) in da.iter_mut().zip(row) {
                            *d += dz[o] * w;
                        }
                    }
                    // through this layer's input dropout and the previous ReLU
                    dz = da.iter().zip(&masks[li]).zip(&zs[li - 1]).map(|((d, m), z)| if *z > 0.0 { d * m } else { 0.0 }).collect();
                }
            }
            let k = 1.0 / batch.len() as f32;
            for li in 0..nl {
                gw[li].iter_mut().for_each(|g| *g *= k);
                gb[li].iter_mut().for_each(|g| *g *= k);
                opt_w[li].step(&mut layers[li].w, &gw[li], 1e-3);
                opt_b[li].step(&mut layers[li].b, &gb[li], 1e-3);
            }
        }
        let m = Mlp { labels: d.labels.clone(), layers: layers.clone() };
        let (vl, _) = loss_and_acc(&m, &vx, &vy);
        if vl < best.0 {
            best = (vl, layers.clone(), epoch);
        } else if epoch - best.2 >= spec.patience {
            break;
        }
    }
    let m = Mlp { labels: d.labels.clone(), layers: best.1 };
    let (val_loss, val_acc) = loss_and_acc(&m, &vx, &vy);
    Ok((m, Report { epochs, val_loss, val_acc, train: tr.len(), val: va.len() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn learns_separable_blobs() {
        let mut rng = Rng::new(3);
        let (mut x, mut y) = (Vec::new(), Vec::new());
        for i in 0..600 {
            let c = i % 3;
            let centre = [[1.0, 0.0], [-1.0, 0.5], [0.0, -1.0]][c];
            x.push(vec![centre[0] + (rng.unit() - 0.5) * 0.6, centre[1] + (rng.unit() - 0.5) * 0.6]);
            y.push(c);
        }
        let d = Data { labels: vec!["a".into(), "b".into(), "c".into()], x, y };
        let spec = Spec { hidden: vec![8], dropout: vec![0.0, 0.0], max_epochs: 200, patience: 20, seed: 1 };
        let (_, r) = train(&d, &spec).unwrap();
        assert!(r.val_acc > 0.97, "acc {}", r.val_acc);
    }

    #[test]
    fn csv_round_trip() {
        let dir = std::env::temp_dir().join(format!("rv-train-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("l.csv"), "\u{feff}a\nb\n").unwrap();
        append_sample(&dir.join("d.csv"), 1, &[0.5, -0.25]).unwrap();
        let d = read_csv(&dir.join("d.csv"), &dir.join("l.csv"), 2).unwrap();
        assert_eq!((d.labels.len(), d.x[0].clone(), d.y[0]), (2, vec![0.5, -0.25], 1));
        std::fs::remove_dir_all(dir).ok();
    }
}
