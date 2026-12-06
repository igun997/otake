//! Runs the layout's steps off the UI thread. A task owns the simulation,
//! steps it once a frame while it moves, and publishes the positions; the
//! view takes them once a frame and draws them. A drag reaches the task as
//! commands: pin a note, let the layout hold its energy, release it.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use gpui_kit::BackgroundExecutor;

use super::force::Simulation;

/// The pace of the layout, one step per frame as d3's timer.
pub const FRAME: Duration = Duration::from_millis(16);

/// What a pointer does to the layout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    /// Holds a note at a graph point, as a drag does.
    Pin {
        node: usize,
        x: f64,
        y: f64,
    },
    Unpin(usize),
    /// The energy the layout settles towards; a drag raises it.
    Energy(f64),
}

#[derive(Default)]
struct State {
    /// Counts the layouts. A task of an older layout stops on its next step.
    generation: u64,
    /// The simulation, while no task steps it.
    sim: Option<Simulation>,
    commands: Vec<Command>,
    /// Whether a task steps the layout.
    running: bool,
    positions: Arc<Vec<(f64, f64)>>,
}

/// A handle to the layout that the view and the task share.
#[derive(Clone, Default)]
pub struct Stepper(Arc<Mutex<State>>);

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Stepper {
    /// Takes over a laid-out simulation. The positions it starts from are the ones shown.
    pub fn install(&self, sim: Simulation) {
        let mut state = lock(&self.0);
        state.generation += 1;
        state.positions = Arc::new(positions_of(&sim));
        state.sim = Some(sim);
        state.commands.clear();
        state.running = false;
    }

    /// The positions of the last published step, in graph units, by node index.
    pub fn positions(&self) -> Arc<Vec<(f64, f64)>> {
        lock(&self.0).positions.clone()
    }

    /// Whether the layout still moves.
    pub fn running(&self) -> bool {
        lock(&self.0).running
    }

    /// Queues commands for the task. Returns the generation of a task to start
    /// when none is running.
    pub fn send(&self, commands: impl IntoIterator<Item = Command>) -> Option<u64> {
        let mut state = lock(&self.0);
        state.commands.extend(commands);
        if state.running {
            return None;
        }
        state.running = true;
        Some(state.generation)
    }

    /// The task of one layout: steps it while it moves or commands come in.
    pub async fn run(self, generation: u64, executor: BackgroundExecutor) {
        let Some(mut sim) = lock(&self.0).sim.take() else {
            return;
        };
        loop {
            let commands = {
                let mut state = lock(&self.0);
                if state.generation != generation {
                    return;
                }
                std::mem::take(&mut state.commands)
            };
            for command in commands {
                match command {
                    Command::Pin { node, x, y } => sim.pin(node, x, y),
                    Command::Unpin(node) => sim.unpin(node),
                    Command::Energy(target) => sim.set_alpha_target(target),
                }
            }

            let moving = sim.step();
            let positions = Arc::new(positions_of(&sim));
            {
                let mut state = lock(&self.0);
                if state.generation != generation {
                    return;
                }
                state.positions = positions;
                if !moving && state.commands.is_empty() {
                    state.sim = Some(sim);
                    state.running = false;
                    return;
                }
            }
            executor.timer(FRAME).await;
        }
    }
}

fn positions_of(sim: &Simulation) -> Vec<(f64, f64)> {
    sim.bodies().iter().map(|body| (body.x, body.y)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::graph::force::Simulation;

    fn layout_of(nodes: usize) -> Simulation {
        Simulation::new(vec![22.0; nodes], &[])
    }

    #[test]
    fn only_the_first_command_starts_a_task() {
        let stepper = Stepper::default();
        stepper.install(layout_of(2));
        assert_eq!(stepper.send([Command::Energy(0.3)]), Some(1));
        assert_eq!(
            stepper.send([Command::Pin {
                node: 0,
                x: 1.0,
                y: 2.0
            }]),
            None
        );
        assert!(stepper.running());
    }

    #[test]
    fn a_new_layout_stops_the_old_task_and_starts_its_own() {
        let stepper = Stepper::default();
        stepper.install(layout_of(2));
        assert_eq!(stepper.send([Command::Energy(0.3)]), Some(1));
        stepper.install(layout_of(3));
        assert!(!stepper.running());
        assert_eq!(stepper.positions().len(), 3);
        assert_eq!(stepper.send([Command::Unpin(0)]), Some(2));
    }
}
