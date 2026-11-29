//! The cluster manager as the console's assistant reaches it (I169): `akit_cluster`'s
//! [`AssistantApi`](akit_cluster::assistant::AssistantApi) as the assistant's
//! [`Cluster`](akit_assistant::cluster::Cluster), fit's `Manager.Assistant()` handed to the
//! assistant's `Options.Cluster`. Neither crate depends on the other: the binary joins them.

use std::time::Duration;

use akit_assistant::ApiAnswer;
use akit_assistant::cluster::{Cluster, LogQuery, MemberAnswer};
use akit_cluster::assistant::AssistantApi;

/// The manager, for the assistant.
pub(crate) struct Manager(pub(crate) AssistantApi);

impl Cluster for Manager {
    fn members(
        &self,
        user: &str,
        group: &str,
        selector: &str,
        status: &str,
    ) -> Result<String, String> {
        self.0.members(user, group, selector, status)
    }

    fn templates(&self, user: &str, name: &str) -> Result<String, String> {
        self.0.templates(user, name)
    }

    fn rollouts(&self, user: &str, id: &str) -> Result<String, String> {
        self.0.rollouts(user, id)
    }

    fn metrics(
        &self,
        user: &str,
        group: &str,
        nodes: &[String],
        wait: Duration,
    ) -> Result<String, String> {
        self.0.metrics(user, group, nodes, wait)
    }

    fn certs(
        &self,
        user: &str,
        group: &str,
        nodes: &[String],
        within_days: u64,
        _wait: Duration,
    ) -> Result<String, String> {
        // The inventory is the poller's: no member is read.
        self.0.certs(user, group, nodes, within_days)
    }

    fn logs(&self, user: &str, q: &LogQuery, wait: Duration) -> Result<String, String> {
        self.0.logs(
            user,
            &q.group,
            &q.nodes,
            &q.logger,
            &q.level,
            &q.contains,
            q.limit,
            wait,
        )
    }

    fn plan_rollout(&self, user: &str, req: &str, wait: Duration) -> Result<String, String> {
        self.0.plan_rollout(user, req, wait)
    }

    fn check_op(&self, user: &str, req: &str) -> Result<String, String> {
        self.0.check_op(user, req)
    }

    fn fix_drift(&self, user: &str, nodes: &[String], wait: Duration) -> Result<String, String> {
        self.0.fix_drift(user, nodes, wait)
    }

    fn member_call(
        &self,
        user: &str,
        member: &str,
        method: &str,
        path: &str,
        body: Vec<u8>,
        wait: Duration,
    ) -> MemberAnswer {
        let r = self.0.member_call(user, member, method, path, body, wait);
        MemberAnswer {
            answer: r.answer.map(|(status, headers, body)| ApiAnswer {
                status,
                headers,
                body,
            }),
            note: r.note,
        }
    }
}
