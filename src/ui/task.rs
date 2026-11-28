//! Travail en arrière-plan : la fenêtre ne se fige jamais.

use eframe::egui::Context;
use std::sync::mpsc::{channel, Receiver, TryRecvError};

/// Une tâche qui envoie un ou plusieurs messages. Abandonner la tâche (drop) fait échouer
/// ses envois : elle s'arrête d'elle-même.
pub struct Task<T> {
    receiver: Receiver<T>,
}

/// Envoie un message ; faux si plus personne n'attend la réponse.
pub type Send<'a, T> = dyn Fn(T) -> bool + Sync + 'a;

impl<T: std::marker::Send + 'static> Task<T> {
    pub fn stream(ctx: &Context, work: impl FnOnce(&Send<T>) + std::marker::Send + 'static) -> Self
    where
        T: std::marker::Send,
    {
        let (sender, receiver) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let sender = std::sync::Mutex::new(sender);
            work(&|message| {
                let sent = sender.lock().is_ok_and(|s| s.send(message).is_ok());
                ctx.request_repaint();
                sent
            });
            ctx.request_repaint();
        });
        Self { receiver }
    }

    /// Une tâche à un seul résultat.
    pub fn run(ctx: &Context, work: impl FnOnce() -> T + std::marker::Send + 'static) -> Self {
        Self::stream(ctx, move |send| {
            send(work());
        })
    }

    /// Tous les messages disponibles et vrai si la tâche est terminée.
    pub fn drain(&self) -> (Vec<T>, bool) {
        let mut out = Vec::new();
        loop {
            match self.receiver.try_recv() {
                Ok(m) => out.push(m),
                Err(TryRecvError::Empty) => return (out, false),
                Err(TryRecvError::Disconnected) => return (out, true),
            }
        }
    }
}

/// Résultat d'une tâche à un seul résultat : la case est vidée quand il arrive.
pub fn take<T: std::marker::Send + 'static>(slot: &mut Option<Task<T>>) -> Option<T> {
    let (mut messages, finished) = slot.as_ref()?.drain();
    if finished || !messages.is_empty() {
        *slot = None;
    }
    messages.pop()
}
