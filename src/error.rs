//! Errors. Every refusal names what was asked for and why it cannot be served;
//! none of them truncates an answer.

/// Why a build or a walk was refused.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TopologyError {
    #[error("class {0} is not registered")]
    UnknownClass(String),
    #[error("relationship {0} is not registered")]
    UnknownRelationship(String),
    #[error("class {0} is already registered")]
    DuplicateClass(String),
    #[error("relationship {0} is already registered")]
    DuplicateRelationship(String),
    #[error(
        "{subclass} (key space {subclass_space}) cannot be a subclass of {superclass} \
         (key space {superclass_space}): a class and its superclass share one key space"
    )]
    SubclassKeySpace {
        subclass: String,
        subclass_space: String,
        superclass: String,
        superclass_space: String,
    },
    #[error("rdfs:subClassOf cycle through {0}")]
    SubclassCycle(String),
    #[error(
        "step {step}: {relationship} starts in key space {expected}, \
         but the walk is in key space {actual}"
    )]
    StepKeySpace {
        step: usize,
        relationship: String,
        expected: String,
        actual: String,
    },
    #[error(
        "{relationship} runs from key space {domain_space} to {range_space}; \
         a transitive path needs a relationship from one key space to itself"
    )]
    NotTransitive {
        relationship: String,
        domain_space: String,
        range_space: String,
    },
    #[error(
        "{relationship} runs from key space {domain_space} to {range_space}; \
         an analytic over a class in key space {key_space} needs relationships \
         from that key space to itself"
    )]
    NotWithinKeySpace {
        relationship: String,
        domain_space: String,
        range_space: String,
        key_space: String,
    },
    #[error("the walk would return more than {limit} rows — refused, not truncated")]
    LimitExceeded { limit: usize },
    /// The walk's work budget: neighbours read (`expand`, `shortest_path`) or
    /// nodes searched (`reachable`). A sibling of `LimitExceeded`, which bounds what a walk
    /// returns rather than what it reads.
    #[error(
        "the walk would make more than {max_visits} visits (max_visits) — refused, not truncated"
    )]
    VisitsExceeded { max_visits: usize },
    #[error("{0}")]
    InvalidArgument(String),
}

pub type Result<T> = std::result::Result<T, TopologyError>;
