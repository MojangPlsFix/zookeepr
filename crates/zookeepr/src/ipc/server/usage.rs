//! The connection side of the usage methods (M4.Q3): `usage.show`, `usage.claude_statusline` and the long
//! operation `usage.refresh`, performed on the daemon's [`Usage`] service, which also gets its [`Host`] here.

use std::sync::Arc;
use std::thread;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::model::EnvId;
use zookeepr_proto::msg::{EventBody, Reply, Response};
use zookeepr_proto::usage::UsageList;

use super::git::worktree::finish;
use super::{Server, Shared};
use crate::agent::sys::Agents;
use crate::core::dispatch::{Outbound, UsageOp, done, result};
use crate::core::list_order::List;
use crate::ipc::clock::DaemonClock;
use crate::ipc::conn::{ClientQueue, encode};
use crate::ipc::hub::{ClientId, Hub};
use crate::usage::provider::Providers;
use crate::usage::{Host, Usage};

impl Server {
    /// Where this environment's programs are.
    pub fn agents(&self) -> &Arc<Agents> {
        &self.shared.agents
    }

    /// Registers the usage providers this daemon runs (the credential roots of its layout).
    pub fn register_usage(&self, providers: Providers) {
        self.shared.usage.register(providers);
    }
}

/// The usage service's window on the daemon: the clock, the hub's events and the timer thread.
struct DaemonHost {
    hub: Arc<Hub>,
    clock: Arc<DaemonClock>,
}

impl Host for DaemonHost {
    fn wall_ms(&self) -> i64 {
        i64::try_from(self.clock.wall_ms()).unwrap_or(i64::MAX)
    }

    fn mono_ms(&self) -> u64 {
        self.clock.mono_ms()
    }

    fn publish_with(&self, build: &dyn Fn() -> Option<EventBody>) {
        self.hub.publish_built(build);
    }

    fn arm_save(&self, at_ms: Option<u64>) {
        self.hub.arm_usage(at_ms);
    }
}

/// The usage service of environment `env`. No provider is registered yet; each provider task adds its own.
pub(super) fn service(env: &EnvId, hub: &Arc<Hub>, clock: &Arc<DaemonClock>) -> Usage {
    let host = DaemonHost {
        hub: Arc::clone(hub),
        clock: Arc::clone(clock),
    };
    Usage::new(env.clone(), Arc::new(host), Vec::new())
}

impl Shared {
    /// An app's `app.view` changed or an app connection left: the usage scheduler polls only while an
    /// app shows and focuses this environment (D50).
    pub(crate) fn usage_view_changed(&self) {
        let watched = self.hub.any_view(|view| view.visible && view.focused);
        self.usage.watch(watched);
    }

    /// Performs a decoded `usage.*` request of client `id` behind `queue`; `false` when it is gone.
    pub(crate) fn usage_op(
        self: &Arc<Self>,
        (id, request): (ClientId, u64),
        op: UsageOp,
        queue: &Arc<ClientQueue>,
    ) -> bool {
        let send = move |queue: &ClientQueue, response: Response| {
            encode(&Outbound::Response(response)).is_some_and(|frame| queue.push(frame))
        };
        match op {
            UsageOp::Show => self.hub.reply_list(id, List::Usage, || {
                let readings = self.usage.readings();
                result(request, Ok(UsageList { readings }))
            }),
            UsageOp::Statusline(post) => {
                self.usage.statusline(&post, &self.prefs_now().0.usage);
                send(queue, done(request))
            }
            UsageOp::Refresh(params) => {
                let reply = move |queue: &ClientQueue, reply: Reply| send(queue, Response { id: request, reply });
                let id = self
                    .ops
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .start(zookeepr_proto::usage::USAGE_REFRESH, self.clock.wall_ms());
                let sent = reply(queue, Reply::Op(id.clone()));
                let (client, worker, op_id) = (Arc::clone(queue), Arc::clone(self), id.clone());
                let started = thread::Builder::new()
                    .name("zk-usage-refresh".to_owned())
                    .spawn(move || {
                        let outcome = worker
                            .usage
                            .refresh(&params, &worker.prefs_now().0.usage)
                            .and_then(|done| {
                                serde_json::to_value(done)
                                    .map_err(|err| ErrorBody::new(ErrorCode::Internal, err.to_string()))
                            });
                        finish(&worker, &op_id, outcome, &|r| reply(&client, r));
                    });
                if let Err(err) = started {
                    tracing::error!(%err, "cannot start the usage reload");
                    let failed = Err(ErrorBody::new(
                        ErrorCode::Internal,
                        format!("cannot start the reload: {err}"),
                    ));
                    finish(self, &id, failed, &|r| reply(queue, r));
                }
                sent
            }
        }
    }
}
