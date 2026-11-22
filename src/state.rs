//! Explicit workflow state machine. Pure: transitions consume state and return
//! effects for the imperative shell to perform. No I/O, clock or environment.

use crate::{judge, json::Json, spec_from_json, EditSpec, Metrics, Verdict};

#[derive(Clone, Debug)]
pub enum Workflow {
    Draft { text: String },
    Parsed { spec: EditSpec },
    Validated { spec: EditSpec },
    Applied { spec: EditSpec, digest: u64 },
    Measured { spec: EditSpec, digest: u64, candidate: Metrics, controls: Vec<Metrics> },
    Judged { spec: EditSpec, digest: u64, metrics: Metrics, verdict: Verdict },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    Print(String),
}

impl Workflow {
    pub fn start(text: String) -> Self { Self::Draft { text } }

    pub fn state_name(&self) -> &'static str {
        match self {
            Self::Draft { .. } => "Draft",
            Self::Parsed { .. } => "Parsed",
            Self::Validated { .. } => "Validated",
            Self::Applied { .. } => "Applied",
            Self::Measured { .. } => "Measured",
            Self::Judged { .. } => "Judged",
        }
    }

    pub fn parse(self) -> Result<Self, String> {
        match self {
            Self::Draft { text } => {
                let root = Json::parse(&text)?;
                let spec = spec_from_json(&root)?;
                Ok(Self::Parsed { spec })
            }
            other => Err(format!("Why: cannot parse from {}. Fix: start in Draft.", other.state_name())),
        }
    }

    pub fn validate(self, n_layers: usize) -> Result<Self, String> {
        match self {
            Self::Parsed { spec } => {
                spec.validate(n_layers)?;
                Ok(Self::Validated { spec })
            }
            other => Err(format!("Why: cannot validate from {}. Fix: parse first.", other.state_name())),
        }
    }

    pub fn apply(self) -> Result<(Self, Effect), String> {
        match self {
            Self::Validated { spec } => {
                let digest = digest_of(&spec);
                let effect = Effect::Print(format!(
                    "Applied spec: {} indices, digest {digest:016x}",
                    spec.total_indices()
                ));
                Ok((Self::Applied { spec, digest }, effect))
            }
            other => Err(format!("Why: cannot apply from {}. Fix: validate first.", other.state_name())),
        }
    }

    pub fn measure(self, candidate: Metrics, controls: Vec<Metrics>) -> Result<Self, String> {
        match self {
            Self::Applied { spec, digest } => {
                if candidate.total == 0 || !candidate.median_tok_s.is_finite() {
                    return Err("Why: measured candidate has no items or an invalid speed.".into());
                }
                Ok(Self::Measured { spec, digest, candidate, controls })
            }
            other => Err(format!("Why: cannot measure from {}. Fix: apply first.", other.state_name())),
        }
    }

    pub fn judge(self, base: Metrics, sanity_drop_pp: f64) -> Result<(Self, Effect), String> {
        match self {
            Self::Measured { spec, digest, candidate, controls } => {
                let verdict = judge(base, candidate, &controls, sanity_drop_pp);
                let effect = Effect::Print(format!("Judged {:?} at q/s {:.3}", verdict, candidate.quality_per_sec()));
                Ok((Self::Judged { spec, digest, metrics: candidate, verdict }, effect))
            }
            other => Err(format!("Why: cannot judge from {}. Fix: measure first.", other.state_name())),
        }
    }
}

fn digest_of(spec: &EditSpec) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in format!("{spec:?}").as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}
