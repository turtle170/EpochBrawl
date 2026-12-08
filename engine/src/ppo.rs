//! A small PPO implementation: two multi-layer perceptrons, masked categorical heads and Adam.
//! Written by hand to keep the engine free of an ML framework.

use crate::brain::{OBS, PER_SLOT};
use crate::fighter::SLOTS;
use crate::sim::{Action, Rng, MOVE_ACTIONS, SLOT_ACTIONS, TARGET_ACTIONS};

const HIDDEN: usize = 64;
const PLAY_SHARPNESS: f32 = 2.0;
const HEADS: [usize; 3] = [MOVE_ACTIONS, SLOT_ACTIONS, TARGET_ACTIONS];
const LOGITS: usize = MOVE_ACTIONS + SLOT_ACTIONS + TARGET_ACTIONS;
const V1_OBS: usize = 96;
const V1_SLOT_ACTIONS: usize = 5;
const V1_LOGITS: usize = MOVE_ACTIONS + V1_SLOT_ACTIONS + TARGET_ACTIONS;

/// Fully connected layers with tanh between them. Weights are stored input by input, then biases.
#[derive(Clone)]
pub struct Mlp {
    sizes: [usize; 4],
    pub params: Vec<f32>,
}

/// Layer outputs kept for the backward pass.
pub struct Trace {
    layers: [Vec<f32>; 4],
}

impl Trace {
    pub fn output(&self) -> &[f32] {
        &self.layers[3]
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    // Separate lanes let the compiler use vector instructions.
    let mut lanes = [0.0f32; 8];
    let (mut ca, mut cb) = (a.chunks_exact(8), b.chunks_exact(8));
    for (x, y) in (&mut ca).zip(&mut cb) {
        for i in 0..8 {
            lanes[i] += x[i] * y[i];
        }
    }
    lanes.iter().sum::<f32>() + ca.remainder().iter().zip(cb.remainder()).map(|(x, y)| x * y).sum::<f32>()
}

fn axpy(out: &mut [f32], k: f32, x: &[f32]) {
    for (o, v) in out.iter_mut().zip(x) {
        *o += k * v;
    }
}

impl Mlp {
    pub fn count(input: usize, output: usize) -> usize {
        let sizes = [input, HIDDEN, HIDDEN, output];
        (0..3).map(|l| (sizes[l] + 1) * sizes[l + 1]).sum()
    }

    pub fn new(input: usize, output: usize, rng: &mut Rng) -> Self {
        let sizes = [input, HIDDEN, HIDDEN, output];
        let mut params = Vec::with_capacity(Self::count(input, output));
        for l in 0..3 {
            let (n_in, n_out) = (sizes[l], sizes[l + 1]);
            // A near-zero last layer starts every choice about equally likely.
            let scale = if l == 2 { 0.01 } else { (3.0 / n_in as f32).sqrt() };
            params.extend((0..n_in * n_out).map(|_| (rng.f32() * 2.0 - 1.0) * scale));
            params.extend(std::iter::repeat_n(0.0, n_out));
        }
        Self { sizes, params }
    }

    pub fn output_bias(&mut self) -> &mut [f32] {
        let n = self.sizes[3];
        let end = self.params.len();
        &mut self.params[end - n..]
    }

    pub fn forward(&self, x: &[f32]) -> Trace {
        let mut layers = [x.to_vec(), vec![0.0; HIDDEN], vec![0.0; HIDDEN], vec![0.0; self.sizes[3]]];
        let mut offset = 0;
        for l in 0..3 {
            let (n_in, n_out) = (self.sizes[l], self.sizes[l + 1]);
            let (weights, rest) = self.params[offset..].split_at(n_in * n_out);
            let (done, next) = layers.split_at_mut(l + 1);
            let (input, out) = (&done[l], &mut next[0]);
            out.copy_from_slice(&rest[..n_out]);
            for (i, &v) in input.iter().enumerate() {
                if v != 0.0 {
                    axpy(out, v, &weights[i * n_out..(i + 1) * n_out]);
                }
            }
            if l < 2 {
                out.iter_mut().for_each(|o| *o = o.tanh());
            }
            offset += (n_in + 1) * n_out;
        }
        Trace { layers }
    }

    /// Add the gradient of the loss to `grads`, given its gradient at the output.
    pub fn backward(&self, trace: &Trace, mut delta: Vec<f32>, grads: &mut [f32]) {
        let mut end = self.params.len();
        for l in (0..3).rev() {
            let (n_in, n_out) = (self.sizes[l], self.sizes[l + 1]);
            let start = end - (n_in + 1) * n_out;
            let input = &trace.layers[l];
            let weights = &self.params[start..start + n_in * n_out];
            let (gw, gb) = grads[start..end].split_at_mut(n_in * n_out);
            axpy(gb, 1.0, &delta);
            let mut below = vec![0.0; n_in];
            for i in 0..n_in {
                let row = i * n_out..(i + 1) * n_out;
                if input[i] != 0.0 {
                    axpy(&mut gw[row.clone()], input[i], &delta);
                }
                if l > 0 {
                    below[i] = dot(&weights[row], &delta) * (1.0 - input[i] * input[i]);
                }
            }
            delta = below;
            end = start;
        }
    }
}

/// Probabilities and log-probabilities of one head, with masked choices at zero.
fn softmax(logits: &[f32], mask: u32) -> ([f32; MOVE_ACTIONS], [f32; MOVE_ACTIONS]) {
    let mut p = [0.0; MOVE_ACTIONS];
    let mut logp = [0.0; MOVE_ACTIONS];
    let allowed = |i: usize| mask >> i & 1 == 1;
    let top = logits.iter().enumerate().filter(|(i, _)| allowed(*i)).map(|(_, v)| *v).fold(f32::MIN, f32::max);
    let mut sum = 0.0;
    for (i, v) in logits.iter().enumerate() {
        if allowed(i) {
            p[i] = (v - top).exp();
            sum += p[i];
        }
    }
    for i in 0..logits.len() {
        if allowed(i) {
            p[i] /= sum;
            logp[i] = logits[i] - top - sum.ln();
        }
    }
    (p, logp)
}

fn masks(slot_mask: u8) -> [u32; 3] {
    [(1 << MOVE_ACTIONS) - 1, slot_mask as u32 | 1, (1 << TARGET_ACTIONS) - 1]
}

fn choices(a: Action) -> [usize; 3] {
    [a.movement as usize, a.slot as usize, a.target as usize]
}

/// What a fighter type has learned: who to be (policy) and how good things look (value).
#[derive(Clone)]
pub struct Net {
    pub policy: Mlp,
    pub value: Mlp,
}

pub struct Choice {
    pub action: Action,
    pub logp: f32,
    pub value: f32,
}

impl Net {
    /// A new brain with a small head start: lean towards walking up and attacking.
    pub fn new(seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let mut policy = Mlp::new(OBS, LOGITS, &mut rng);
        let bias = policy.output_bias();
        bias[crate::sim::movement::APPROACH as usize] = 2.0;
        for slot in 1..SLOT_ACTIONS {
            bias[MOVE_ACTIONS + slot] = 2.0;
        }
        bias[MOVE_ACTIONS + SLOT_ACTIONS] = 0.5;
        Self { policy, value: Mlp::new(OBS, 1, &mut rng) }
    }

    pub fn param_count() -> usize {
        Mlp::count(OBS, LOGITS) + Mlp::count(OBS, 1)
    }

    pub fn params(&self) -> impl Iterator<Item = f32> + '_ {
        self.policy.params.iter().chain(&self.value.params).copied()
    }

    /// The size of a v0.1.0 brain: 96 inputs and four move slots.
    pub fn v1_param_count() -> usize {
        Mlp::count(V1_OBS, V1_LOGITS) + Mlp::count(V1_OBS, 1)
    }

    /// Convert a v0.1.0 brain. `slots[k]` is where its move `k` sits now. Everything learned is
    /// kept; new inputs start unconnected and new moves start as attractive as the old ones.
    pub fn from_v1(params: &[f32], slots: &[usize]) -> Result<Self, String> {
        if params.len() != Self::v1_param_count() || params.iter().any(|p| !p.is_finite()) {
            return Err("the brain file does not fit this version of the game".into());
        }
        // Where each old input goes now.
        let input = |i: usize| -> Option<usize> {
            match i {
                0..9 => Some(i),
                9..49 => slots.get((i - 9) / PER_SLOT).map(|&s| 9 + s * PER_SLOT + (i - 9) % PER_SLOT),
                _ => Some(i + 9 + SLOTS * PER_SLOT - 49),
            }
        };
        let (old_policy, old_value) = params.split_at(Mlp::count(V1_OBS, V1_LOGITS));
        let mut net = Self::new(0);
        let first = HIDDEN * OBS;
        for (mlp, old) in [(&mut net.policy, old_policy), (&mut net.value, old_value)] {
            mlp.params[..first].fill(0.0);
            for i in 0..V1_OBS {
                if let Some(to) = input(i) {
                    mlp.params[to * HIDDEN..(to + 1) * HIDDEN].copy_from_slice(&old[i * HIDDEN..(i + 1) * HIDDEN]);
                }
            }
            // The first biases and the whole middle layer are unchanged in shape.
            let middle = HIDDEN + (HIDDEN + 1) * HIDDEN;
            mlp.params[first..first + middle].copy_from_slice(&old[HIDDEN * V1_OBS..HIDDEN * V1_OBS + middle]);
        }
        let start = HIDDEN * V1_OBS + HIDDEN + (HIDDEN + 1) * HIDDEN;
        net.value.params[first + HIDDEN + (HIDDEN + 1) * HIDDEN..].copy_from_slice(&old_value[start..]);

        // The last policy layer: one weight per hidden unit and output, then one bias per output.
        // Which old output each new one copies; moves that are new take the average of the old.
        let old_move = |new: usize| slots.iter().position(|&s| s + 1 == new).map(|k| MOVE_ACTIONS + 1 + k);
        let sources = |out: usize| -> Vec<usize> {
            if out < MOVE_ACTIONS + 1 {
                vec![out]
            } else if out >= MOVE_ACTIONS + SLOT_ACTIONS {
                vec![out - MOVE_ACTIONS - SLOT_ACTIONS + MOVE_ACTIONS + V1_SLOT_ACTIONS]
            } else {
                match old_move(out - MOVE_ACTIONS) {
                    Some(from) => vec![from],
                    None => (0..slots.len()).map(|k| MOVE_ACTIONS + 1 + k).collect(),
                }
            }
        };
        let tail = &old_policy[start..];
        let at = first + HIDDEN + (HIDDEN + 1) * HIDDEN;
        for out in 0..LOGITS {
            let from = sources(out);
            let mean = |offset: usize, stride: usize| from.iter().map(|f| tail[offset + stride + f]).sum::<f32>() / from.len().max(1) as f32;
            for h in 0..HIDDEN {
                net.policy.params[at + h * LOGITS + out] = mean(0, h * V1_LOGITS);
            }
            net.policy.params[at + HIDDEN * LOGITS + out] = mean(HIDDEN * V1_LOGITS, 0);
        }
        Ok(net)
    }

    /// Rebuild from stored numbers, refusing anything of the wrong size or not finite.
    pub fn from_params(params: &[f32]) -> Result<Self, String> {
        if params.len() != Self::param_count() || params.iter().any(|p| !p.is_finite()) {
            return Err("the brain file does not fit this version of the game".into());
        }
        let mut net = Self::new(0);
        let split = net.policy.params.len();
        net.policy.params.copy_from_slice(&params[..split]);
        net.value.params.copy_from_slice(&params[split..]);
        Ok(net)
    }

    /// Sample an action. The slot head only offers moves in `slot_mask`.
    pub fn act(&self, obs: &[f32; OBS], slot_mask: u8, rng: &mut Rng) -> Choice {
        self.sample(obs, slot_mask, rng, 1.0)
    }

    /// Like `act` but leaning harder on the favourite choices, for fights that are not practice.
    /// The returned log-probability is of the sharpened choice, so it must not be trained on.
    pub fn play(&self, obs: &[f32; OBS], slot_mask: u8, rng: &mut Rng) -> Action {
        self.sample(obs, slot_mask, rng, PLAY_SHARPNESS).action
    }

    fn sample(&self, obs: &[f32; OBS], slot_mask: u8, rng: &mut Rng, sharpness: f32) -> Choice {
        let mut out = self.policy.forward(obs);
        out.layers[3].iter_mut().for_each(|v| *v *= sharpness);
        let masks = masks(slot_mask);
        let mut picked = [0usize; 3];
        let mut total = 0.0;
        let mut offset = 0;
        for h in 0..3 {
            let (p, logp) = softmax(&out.output()[offset..offset + HEADS[h]], masks[h]);
            let mut roll = rng.f32();
            let mut index = 0;
            for (i, &v) in p.iter().enumerate().take(HEADS[h]) {
                if v > 0.0 {
                    index = i;
                    roll -= v;
                    if roll <= 0.0 {
                        break;
                    }
                }
            }
            picked[h] = index;
            total += logp[index];
            offset += HEADS[h];
        }
        Choice {
            action: Action { movement: picked[0] as u8, slot: picked[1] as u8, target: picked[2] as u8 },
            logp: total,
            value: self.value_of(obs),
        }
    }

    pub fn value_of(&self, obs: &[f32; OBS]) -> f32 {
        self.value.forward(obs).output()[0]
    }
}

#[derive(Clone)]
pub struct Sample {
    pub obs: [f32; OBS],
    pub mask: u8,
    pub action: Action,
    pub logp: f32,
    pub advantage: f32,
    /// Discounted return the value network should predict.
    pub target: f32,
}

#[derive(Clone, Copy)]
pub struct Hyper {
    pub learning_rate: f32,
    pub clip: f32,
    pub entropy: f32,
    pub epochs: usize,
}

const MINIBATCH: usize = 256;
const MAX_GRAD_NORM: f32 = 0.5;

#[derive(Clone)]
struct Adam {
    m: Vec<f32>,
    v: Vec<f32>,
    t: i32,
}

impl Adam {
    fn new(n: usize) -> Self {
        Self { m: vec![0.0; n], v: vec![0.0; n], t: 0 }
    }

    fn step(&mut self, params: &mut [f32], grads: &[f32], rate: f32) {
        self.t += 1;
        let (b1, b2) = (0.9f32, 0.999f32);
        let rate = rate * (1.0 - b2.powi(self.t)).sqrt() / (1.0 - b1.powi(self.t));
        for i in 0..params.len() {
            self.m[i] = b1 * self.m[i] + (1.0 - b1) * grads[i];
            self.v[i] = b2 * self.v[i] + (1.0 - b2) * grads[i] * grads[i];
            params[i] -= rate * self.m[i] / (self.v[i].sqrt() + 1e-8);
        }
    }
}

fn clip_norm(grads: &mut [f32]) {
    let norm = grads.iter().map(|g| g * g).sum::<f32>().sqrt();
    if norm > MAX_GRAD_NORM {
        let k = MAX_GRAD_NORM / norm;
        grads.iter_mut().for_each(|g| *g *= k);
    }
}

/// Gradient of the policy loss for one sample at the logits.
fn policy_delta(logits: &[f32], s: &Sample, advantage: f32, hyper: &Hyper) -> Vec<f32> {
    let masks = masks(s.mask);
    let picked = choices(s.action);
    let mut heads = Vec::with_capacity(3);
    let mut logp_total = 0.0;
    let mut offset = 0;
    for h in 0..3 {
        let (p, logp) = softmax(&logits[offset..offset + HEADS[h]], masks[h]);
        logp_total += logp[picked[h]];
        heads.push((p, logp));
        offset += HEADS[h];
    }
    let ratio = (logp_total - s.logp).clamp(-20.0, 20.0).exp();
    let clipped = ratio.clamp(1.0 - hyper.clip, 1.0 + hyper.clip);
    // The loss is -min(ratio * A, clipped * A); the clipped branch has no gradient.
    let push = if ratio * advantage <= clipped * advantage { -ratio * advantage } else { 0.0 };
    let mut delta = vec![0.0; LOGITS];
    let mut offset = 0;
    for h in 0..3 {
        let (p, logp) = &heads[h];
        let entropy: f32 = -(0..HEADS[h]).map(|i| p[i] * logp[i]).sum::<f32>();
        for i in 0..HEADS[h] {
            if masks[h] >> i & 1 == 1 {
                let chosen = (i == picked[h]) as u8 as f32;
                delta[offset + i] = push * (chosen - p[i]) + hyper.entropy * p[i] * (logp[i] + entropy);
            }
        }
        offset += HEADS[h];
    }
    delta
}

/// The part of a brain that only training needs.
#[derive(Clone)]
pub struct Learner {
    pub net: Net,
    policy_opt: Adam,
    value_opt: Adam,
}

impl Learner {
    pub fn new(net: Net) -> Self {
        let (p, v) = (net.policy.params.len(), net.value.params.len());
        Self { net, policy_opt: Adam::new(p), value_opt: Adam::new(v) }
    }

    /// One PPO update over a batch of fresh experience.
    pub fn update(&mut self, batch: &mut [Sample], hyper: &Hyper, rng: &mut Rng) {
        if batch.len() < 2 {
            return;
        }
        let mean = batch.iter().map(|s| s.advantage).sum::<f32>() / batch.len() as f32;
        let var = batch.iter().map(|s| (s.advantage - mean).powi(2)).sum::<f32>() / batch.len() as f32;
        let std = var.sqrt().max(1e-5);
        let mut order: Vec<usize> = (0..batch.len()).collect();
        let mut policy_grad = vec![0.0; self.net.policy.params.len()];
        let mut value_grad = vec![0.0; self.net.value.params.len()];
        for _ in 0..hyper.epochs {
            for i in (1..order.len()).rev() {
                order.swap(i, rng.below(i + 1));
            }
            for chunk in order.chunks(MINIBATCH) {
                policy_grad.fill(0.0);
                value_grad.fill(0.0);
                let scale = 1.0 / chunk.len() as f32;
                for &i in chunk {
                    let s = &batch[i];
                    let trace = self.net.policy.forward(&s.obs);
                    let mut delta = policy_delta(trace.output(), s, (s.advantage - mean) / std, hyper);
                    delta.iter_mut().for_each(|d| *d *= scale);
                    self.net.policy.backward(&trace, delta, &mut policy_grad);
                    let trace = self.net.value.forward(&s.obs);
                    let error = (trace.output()[0] - s.target).clamp(-10.0, 10.0);
                    self.net.value.backward(&trace, vec![error * scale], &mut value_grad);
                }
                clip_norm(&mut policy_grad);
                clip_norm(&mut value_grad);
                self.policy_opt.step(&mut self.net.policy.params, &policy_grad, hyper.learning_rate);
                self.value_opt.step(&mut self.net.value.params, &value_grad, hyper.learning_rate * 3.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obs(rng: &mut Rng) -> [f32; OBS] {
        std::array::from_fn(|_| rng.f32() * 2.0 - 1.0)
    }

    #[test]
    fn backward_matches_finite_differences() {
        let mut rng = Rng::new(3);
        let mut net = Mlp::new(OBS, 4, &mut rng);
        let end = net.params.len();
        // Bigger last-layer weights so gradients reach the first layer measurably.
        net.params[end - 4 * (HIDDEN + 1)..].iter_mut().for_each(|p| *p = rng.f32() - 0.5);
        let x = obs(&mut rng);
        let weights = [0.7, -1.3, 0.4, 2.0];
        let loss = |net: &Mlp| net.forward(&x).output().iter().zip(weights).map(|(o, w)| o * w).sum::<f32>();
        let mut grads = vec![0.0; end];
        net.backward(&net.forward(&x), weights.to_vec(), &mut grads);
        for i in [0, 97, 4000, 6200, 7000, end - 300, end - 2] {
            let mut up = net.clone();
            up.params[i] += 1e-2;
            let mut down = net.clone();
            down.params[i] -= 1e-2;
            let numeric = (loss(&up) - loss(&down)) / 2e-2;
            assert!((numeric - grads[i]).abs() < 2e-2 + 0.05 * grads[i].abs(), "param {i}: {numeric} vs {}", grads[i]);
        }
    }

    #[test]
    fn learns_to_prefer_the_rewarded_action() {
        let mut rng = Rng::new(5);
        let mut learner = Learner::new(Net::new(1));
        let state = obs(&mut rng);
        let hyper = Hyper { learning_rate: 3e-3, clip: 0.2, entropy: 0.0, epochs: 4 };
        for _ in 0..30 {
            let mut batch: Vec<Sample> = (0..256)
                .map(|_| {
                    let c = learner.net.act(&state, 0b111, &mut rng);
                    let reward = if c.action.movement == 6 && c.action.slot == 0 { 1.0 } else { 0.0 };
                    Sample { obs: state, mask: 0b111, action: c.action, logp: c.logp, advantage: reward - c.value, target: reward }
                })
                .collect();
            learner.update(&mut batch, &hyper, &mut rng);
        }
        let wins = (0..200)
            .map(|_| learner.net.act(&state, 0b111, &mut rng).action)
            .filter(|a| a.movement == 6 && a.slot == 0)
            .count();
        assert!(wins > 150, "chose the rewarded action {wins}/200 times");
    }

    #[test]
    fn masked_moves_are_never_chosen_and_head_start_leans_to_attack() {
        let mut rng = Rng::new(9);
        let net = Net::new(4);
        let state = obs(&mut rng);
        let mut approach = 0;
        let mut attack = 0;
        for _ in 0..500 {
            let c = net.act(&state, 0b00101, &mut rng);
            assert!(c.action.slot == 0 || c.action.slot == 2);
            assert!(c.logp.is_finite() && c.value.is_finite());
            approach += (c.action.movement == crate::sim::movement::APPROACH) as u32;
            attack += (c.action.slot == 2) as u32;
        }
        assert!(approach > 200 && attack > 380, "{approach} {attack}");
    }

    #[test]
    fn a_v1_brain_behaves_the_same_after_conversion() {
        let mut rng = Rng::new(21);
        let random = |mlp: &mut Mlp, rng: &mut Rng| mlp.params.iter_mut().for_each(|p| *p = rng.f32() * 0.4 - 0.2);
        let (mut policy, mut value) = (Mlp::new(V1_OBS, V1_LOGITS, &mut rng), Mlp::new(V1_OBS, 1, &mut rng));
        random(&mut policy, &mut rng);
        random(&mut value, &mut rng);
        let params: Vec<f32> = policy.params.iter().chain(&value.params).copied().collect();
        // A swordsman: its first move became the basic attack, its second the first skill.
        let slots = [crate::fighter::BASIC, 0];
        let net = Net::from_v1(&params, &slots).unwrap();
        let old: Vec<f32> = (0..V1_OBS).map(|i| if (29..49).contains(&i) { 0.0 } else { rng.f32() - 0.5 }).collect();
        let mut new = [0.0; OBS];
        new[..9].copy_from_slice(&old[..9]);
        for (k, &s) in slots.iter().enumerate() {
            new[9 + s * PER_SLOT..][..PER_SLOT].copy_from_slice(&old[9 + k * PER_SLOT..][..PER_SLOT]);
        }
        new[9 + SLOTS * PER_SLOT..][..V1_OBS - 49].copy_from_slice(&old[49..]);
        // New inputs must not disturb it.
        new[OBS - 7..].fill(1.0);
        assert!((net.value_of(&new) - value.forward(&old).output()[0]).abs() < 1e-5);
        let (a, b) = (net.policy.forward(&new), policy.forward(&old));
        let (a, b) = (a.output(), b.output());
        let close = |x: usize, y: usize| assert!((a[x] - b[y]).abs() < 1e-5, "logit {x} against old {y}: {} {}", a[x], b[y]);
        (0..MOVE_ACTIONS + 1).for_each(|i| close(i, i));
        close(MOVE_ACTIONS + 1 + slots[0], MOVE_ACTIONS + 1);
        close(MOVE_ACTIONS + 1 + slots[1], MOVE_ACTIONS + 2);
        (0..TARGET_ACTIONS).for_each(|t| close(MOVE_ACTIONS + SLOT_ACTIONS + t, MOVE_ACTIONS + V1_SLOT_ACTIONS + t));
        let average = (b[MOVE_ACTIONS + 1] + b[MOVE_ACTIONS + 2]) / 2.0;
        assert!((a[MOVE_ACTIONS + 1 + crate::fighter::SPECIAL] - average).abs() < 1e-5);
        assert!(Net::from_v1(&params[1..], &slots).is_err());
    }

    #[test]
    fn stored_brains_round_trip_and_junk_is_refused() {
        let net = Net::new(11);
        let params: Vec<f32> = net.params().collect();
        assert_eq!(Net::from_params(&params).unwrap().params().collect::<Vec<_>>(), params);
        assert!(Net::from_params(&params[1..]).is_err());
        let mut bad = params;
        bad[5] = f32::NAN;
        assert!(Net::from_params(&bad).is_err());
    }
}
