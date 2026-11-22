//! Explicit workflow state machine. Pure: transitions consume state and return
//! effects for the imperative shell to perform. No I/O, clock or environment.

use crate::{
    analyst::propose,
    gguf::{edit_tensor_report, PrecisionReport},
    harness::Report,
    judge, json::Json, spec_from_json, EditSpec, Metrics, Verdict,
};

#[derive(Clone, Debug)]
pub enum Workflow {
    Draft { text: String },
    Proposed { spec: EditSpec },
    Approved { spec: EditSpec },
    Parsed { spec: EditSpec },
    Validated { spec: EditSpec },
    Applied { spec: EditSpec, digest: u64 },
    Edited { spec: EditSpec, digest: u64, gguf_digest: u64 },
    Probed { spec: EditSpec, digest: u64, gguf_digest: u64 },
    Measured { spec: EditSpec, digest: u64, candidate: Metrics, controls: Vec<Metrics> },
    Judged { spec: EditSpec, digest: u64, metrics: Metrics, verdict: Verdict },
    Reported { spec: EditSpec, digest: u64, verdict: Verdict },
    Published { spec: EditSpec, digest: u64 },
    Walled { spec: EditSpec, digest: u64, verdict: crate::harness::WallVerdict },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Print(String),
    WriteGguf { path: String, bytes: Vec<u8>, precision: PrecisionReport },
    RunProbe { command: String, timeout_ms: u64 },
    WriteReport { path: String, text: String, log_line: String },
    WriteSpec { path: String, text: String },
    WriteArticle { path: String, text: String },
    WriteWall { path: String, text: String },
}

impl Workflow {
    pub fn start(text: String) -> Self { Self::Draft { text } }

    /// Enter the workflow from an analyst signal file. The proposal is capped
    /// and deduplicated by the pure adapter; it is not yet approved.
    pub fn from_analyst(text: String) -> Result<Self, String> {
        let root = Json::parse(&text)?;
        let spec = propose(&root)?;
        Ok(Self::Proposed { spec })
    }

    /// Human gate: only the literal "human" approval from the shell may unlock
    /// a proposal. The core never reads an environment variable itself.
    pub fn approve(self, approver: &str) -> Result<Self, String> {
        match self {
            Self::Proposed { spec } => {
                if approver != "human" {
                    return Err("Why: analyst proposals need human approval. Fix: set ANVIL_APPROVER=human for this run.".into());
                }
                Ok(Self::Approved { spec })
            }
            other => Err(format!("Why: cannot approve from {}. Fix: start from an analyst proposal.", other.state_name())),
        }
    }

    pub fn spec(&self) -> Option<&EditSpec> {
        match self {
            Self::Proposed { spec } | Self::Approved { spec } | Self::Parsed { spec }
            | Self::Validated { spec } | Self::Applied { spec, .. }
            | Self::Edited { spec, .. } | Self::Probed { spec, .. }
            | Self::Measured { spec, .. } | Self::Judged { spec, .. }
            | Self::Reported { spec, .. } | Self::Published { spec, .. }
            | Self::Walled { spec, .. } => Some(spec),
            Self::Draft { .. } => None,
        }
    }

    pub fn state_name(&self) -> &'static str {
        match self {
            Self::Draft { .. } => "Draft",
            Self::Proposed { .. } => "Proposed",
            Self::Approved { .. } => "Approved",
            Self::Parsed { .. } => "Parsed",
            Self::Validated { .. } => "Validated",
            Self::Applied { .. } => "Applied",
            Self::Edited { .. } => "Edited",
            Self::Probed { .. } => "Probed",
            Self::Measured { .. } => "Measured",
            Self::Judged { .. } => "Judged",
            Self::Reported { .. } => "Reported",
            Self::Published { .. } => "Published",
            Self::Walled { .. } => "Walled",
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
            Self::Parsed { spec } | Self::Approved { spec } => {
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

    /// Edit a real f32 tensor in the provided GGUF bytes. The shell owns the
    /// file and the mmap; the core only transforms bytes and requests a write.
    pub fn edit(self, bytes: &[u8], tensor: &str, out_path: String) -> Result<(Self, Effect), String> {
        match self {
            Self::Validated { spec } => {
                let (edited, precision) = edit_tensor_report(bytes, tensor, &spec)?;
                let gguf_digest = digest_bytes(&edited);
                let digest = digest_of(&spec);
                let effect = Effect::WriteGguf { path: out_path, bytes: edited, precision };
                Ok((Self::Edited { spec, digest, gguf_digest }, effect))
            }
            other => Err(format!("Why: cannot edit from {}. Fix: validate first.", other.state_name())),
        }
    }

    /// Apply the multi-family confirmation wall to a log supplied by the shell.
    pub fn wall(self, log_text: &str, min_families: usize) -> Result<(Self, Effect), String> {
        match self {
            Self::Reported { spec, digest, .. } => {
                let audit = crate::harness::confirm_wall(log_text, min_families)?;
                let effect = Effect::WriteWall {
                    path: "runs/wall.json".to_string(),
                    text: crate::harness::wall_text(&audit, min_families),
                };
                Ok((Self::Walled { spec, digest, verdict: audit.verdict }, effect))
            }
            other => Err(format!("Why: cannot apply the wall from {}. Fix: report first.", other.state_name())),
        }
    }

    /// Publish a claim table built from measurement logs. The core only checks
    /// the transition; the shell owns the article file.
    pub fn articles(self, markdown: String) -> Result<(Self, Effect), String> {
        match self {
            Self::Reported { spec, digest, .. } => {
                let effect = Effect::WriteArticle {
                    path: "runs/claims.md".to_string(),
                    text: markdown,
                };
                Ok((Self::Published { spec, digest }, effect))
            }
            other => Err(format!("Why: cannot publish from {}. Fix: report first.", other.state_name())),
        }
    }

    /// Turn a judged run into a report effect. The shell writes the report and
    /// appends the mandatory measurement log (project guideline).
    pub fn report(self, report: Report) -> Result<(Self, Effect), String> {
        match self {
            Self::Judged { spec, digest, .. } => {
                let mut log_line = format!(
                    "{{\"spec_digest\":\"{digest:016x}\",\"manifest_hash\":{},\"passed\":{},\"total\":{},\"median_tok_s\":{:.3},\"qualityPerSec\":{:.3},\"verdict\":\"{:?}\"",
                    report.manifest_hash, report.metrics.passed, report.metrics.total,
                    report.metrics.median_tok_s, report.metrics.quality_per_sec(), report.verdict
                );
                if let Some(err) = report.precision_max_abs_error {
                    log_line.push_str(&format!(",\"precision_max_abs_error\":{err:.6}"));
                }
                log_line.push('}');
                let effect = Effect::WriteReport {
                    path: "runs/report.json".to_string(),
                    text: crate::harness::report_text(&report),
                    log_line,
                };
                Ok((Self::Reported { spec, digest, verdict: report.verdict }, effect))
            }
            other => Err(format!("Why: cannot report from {}. Fix: judge first.", other.state_name())),
        }
    }

    /// Ask the shell to run a probe command with a bounded timeout. The core
    /// never spawns a process and never reads a clock.
    pub fn probe_with_timeout(self, command: String, timeout_ms: u64) -> Result<(Self, Effect), String> {
        if timeout_ms == 0 {
            return Err("Why: probe timeout must be positive. Fix: pass --timeout-ms >= 1.".into());
        }
        match self {
            Self::Edited { spec, digest, gguf_digest } => {
                let effect = Effect::RunProbe { command, timeout_ms };
                Ok((Self::Probed { spec, digest, gguf_digest }, effect))
            }
            other => Err(format!("Why: cannot probe from {}. Fix: edit first.", other.state_name())),
        }
    }

    pub fn probe(self, command: String) -> Result<(Self, Effect), String> {
        self.probe_with_timeout(command, 30_000)
    }

    pub fn measure(self, candidate: Metrics, controls: Vec<Metrics>) -> Result<Self, String> {
        match self {
            Self::Applied { spec, digest } | Self::Probed { spec, digest, .. } => {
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

fn digest_bytes(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn digest_of(spec: &EditSpec) -> u64 {
    digest_bytes(format!("{spec:?}").as_bytes())
}
