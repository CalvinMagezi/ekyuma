use std::net::{IpAddr, ToSocketAddrs};

use ekyuma_net::{Resolve, ResolveFailure};

/// The operating system's resolver. A live run uses this; a recorded run replays the answers it
/// saw through `StaticResolver`. The door checks every answer, so this never decides anything.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemResolver;

impl Resolve for SystemResolver {
    fn resolve(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, ResolveFailure> {
        (host, port)
            .to_socket_addrs()
            .map(|it| it.map(|a| a.ip()).collect())
            .map_err(|_| ResolveFailure)
    }
}
