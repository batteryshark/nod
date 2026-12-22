use serde::Serialize;

use crate::models::{Decision, DecisionRequest, DecisionResolution, RequestStatus, UserDecision};

/// Decision-focused projection of a request (status, recorded decisions, and the
/// digest), used by the decision and wait responses. The full request wire shape
/// is `nod_proto::Request`, built via `DecisionRequest::to_wire`.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct RequestDecisionView {
    pub request_id: String,
    pub status: RequestStatus,
    pub decision: Option<Decision>,
    pub decisions: Vec<UserDecision>,
    pub decision_resolution: DecisionResolution,
    pub recipients: Vec<String>,
    pub pending_recipients: Vec<String>,
    pub request_digest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timed_out: Option<bool>,
}

impl RequestDecisionView {
    pub(crate) fn from_request(request: &DecisionRequest) -> Self {
        Self {
            request_id: request.id.clone(),
            status: request.status.clone(),
            decision: request.decision.clone(),
            decisions: request.user_decisions.clone(),
            decision_resolution: request.decision_resolution.clone(),
            recipients: request.recipients.clone(),
            pending_recipients: pending_recipients(request),
            request_digest: request.to_wire().request_digest,
            timed_out: None,
        }
    }

    pub(crate) fn mark_timed_out(&mut self) {
        self.timed_out = Some(true);
    }
}

fn pending_recipients(request: &DecisionRequest) -> Vec<String> {
    if request.decision_resolution != DecisionResolution::PerUser
        || request.status != RequestStatus::Pending
    {
        return Vec::new();
    }
    request
        .recipients
        .iter()
        .filter(|user_id| {
            !request
                .user_decisions
                .iter()
                .any(|decision| &decision.user_id == *user_id)
        })
        .cloned()
        .collect()
}
