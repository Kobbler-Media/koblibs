use std::sync::Arc;

use parking_lot::{ArcMutexGuard, Mutex, RawMutex};
use smoltcp::{
    iface::{SocketHandle, SocketSet},
    socket::{Socket, tcp, udp},
};

/// Added for kobload: sockets `TcpListener` took out of its backlog, not yet registered. They go
/// in while the listener's socket is locked, and `Sockets::with` takes them out once it holds
/// every lock, so the stack never runs without them: a segment that arrived then was answered
/// with a reset.
pub type Accepted = Mutex<Vec<crate::Shared<tcp::Socket<'static>>>>;

pub struct Sockets {
    set: SocketSet<'static>,
    tcp: SocketsInner<tcp::Socket<'static>>,
    udp: SocketsInner<udp::Socket<'static>>,
}

impl Sockets {
    pub fn new() -> Self {
        Self {
            set: SocketSet::new(Vec::new()),
            tcp: SocketsInner::new(),
            udp: SocketsInner::new(),
        }
    }

    pub fn register_tcp(&mut self, socket: crate::Shared<tcp::Socket<'static>>) {
        self.tcp.register(socket);
    }

    pub fn register_udp(&mut self, socket: crate::Shared<udp::Socket<'static>>) {
        self.udp.register(socket);
    }

    pub fn close(&mut self, accepted: &Accepted) {
        self.tcp.close();
        for socket in accepted.lock().iter() {
            if let Some(socket) = &mut *socket.lock() {
                socket.abort();
            }
        }
        self.udp.close();
    }

    pub fn with<T>(&mut self, accepted: &Accepted, f: impl FnOnce(&mut SocketSet) -> T) -> T {
        let Self { set, tcp, udp } = self;

        tcp.lock(set);
        for socket in accepted.lock().drain(..) {
            SocketsInner::lock_one(&mut tcp.guards, &socket, set);
            tcp.register(socket);
        }
        udp.lock(set);
        let result = f(set);

        tcp.unlock(set);
        udp.unlock(set);
        result
    }
}

type Guard<T> = (SocketHandle, ArcMutexGuard<RawMutex, Option<T>>);

struct SocketsInner<T> {
    sockets: Vec<crate::Shared<T>>,
    guards: Vec<Guard<T>>,
}

impl<T> SocketsInner<T> {
    const fn new() -> Self {
        Self {
            sockets: Vec::new(),
            guards: Vec::new(),
        }
    }

    fn register(&mut self, socket: crate::Shared<T>) {
        // Modified for kobload: only a slot the stack is done with. A dropped connection's socket
        // still has its reset to send, without which the other end kept the connection.
        let slot = self
            .sockets
            .iter_mut()
            .position(|s| matches!(Arc::get_mut(s).map(Mutex::get_mut), Some(None)));

        if let Some(slot) = slot {
            self.sockets[slot] = socket;
        } else {
            self.sockets.push(socket);
        }
    }
}

impl SocketsInner<tcp::Socket<'static>> {
    fn close(&mut self) {
        for socket in &mut self.sockets {
            if let Some(socket) = &mut *socket.lock() {
                socket.abort();
            }
        }
    }

    fn lock(&mut self, set: &mut SocketSet<'static>) {
        let Self { sockets, guards } = self;

        for socket in sockets {
            Self::lock_one(guards, socket, set);
        }
    }

    fn lock_one(
        guards: &mut Vec<Guard<tcp::Socket<'static>>>,
        socket: &crate::Shared<tcp::Socket<'static>>,
        set: &mut SocketSet<'static>,
    ) {
        let mut guard = socket.lock_arc();
        if let Some(mut socket) = guard.take() {
            if Arc::strong_count(ArcMutexGuard::mutex(&guard)) == 2 {
                socket.abort();
            }
            guards.push((set.add(socket), guard));
        }
    }

    fn unlock(&mut self, set: &mut SocketSet<'static>) {
        let Self { guards, .. } = self;

        while let Some((handle, mut guard)) = guards.pop() {
            if let Socket::Tcp(socket) = set.remove(handle) {
                if let (tcp::State::Closed, None) = (socket.state(), socket.local_endpoint()) {
                    continue;
                }
                guard.replace(socket);
            }
        }
    }
}

impl SocketsInner<udp::Socket<'static>> {
    fn close(&mut self) {
        for socket in &mut self.sockets {
            if let Some(socket) = &mut *socket.lock() {
                socket.close();
            }
        }
    }

    fn lock(&mut self, set: &mut SocketSet<'static>) {
        let Self { sockets, guards } = self;

        for socket in sockets {
            let mut guard = socket.lock_arc();
            if let Some(socket) = guard.take() {
                guards.push((set.add(socket), guard));
            }
        }
    }

    fn unlock(&mut self, set: &mut SocketSet<'static>) {
        let Self { guards, .. } = self;

        while let Some((handle, mut guard)) = guards.pop() {
            if let Socket::Udp(socket) = set.remove(handle) {
                if Arc::strong_count(ArcMutexGuard::mutex(&guard)) == 2 {
                    continue;
                }
                guard.replace(socket);
            }
        }
    }
}
