use super::*;
use lumo_ports::Initializer;
use tokio::time::{Duration, timeout};

// An unavailable observation must not turn an already completed task into a failure.
// Bound each entire multi-repository pass, including history queries.
const BUDGET: Duration = Duration::from_secs(3);
impl<J: Journal, A: Agent, G: Git, S: Initializer> Tasks<J, A, G, S> {
    pub(super) async fn begin_round(&self, ws: &Workspace) -> Vec<(String, Option<Sample>)> {
        let Some(git) = &ws.git else { return vec![] };
        let mut entries = git
            .repositories
            .iter()
            .map(|r| (r.source.path.to_string_lossy().into_owned(), None))
            .collect::<Vec<_>>();
        let _ = timeout(BUDGET, async {
            for (repo, (_, slot)) in git.repositories.iter().zip(&mut entries) {
                *slot = self.git.sample(repo, None).await.ok();
            }
        })
        .await;
        entries
    }
    pub(super) async fn end_round(&self, work: &mut Work, starts: &[(String, Option<Sample>)]) {
        let Some(git) = &work.workspace.git else {
            return;
        };
        let _ = timeout(BUDGET, async {
            for ((r, report), (_, start)) in git
                .repositories
                .iter()
                .zip(&mut work.run.rounds)
                .zip(starts)
            {
                let Ok(end) = self.git.sample(r, start.as_ref()).await else {
                    continue;
                };
                report.compare(start.as_ref(), &end);
                if let Some(first) = start {
                    report.commits = self.git.commits(r, &first.point, &end.point).await.ok();
                }
            }
        })
        .await;
    }
}
