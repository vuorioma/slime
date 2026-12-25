//! The thread that meshes, bakes and exports, so that the window stays alive
//! meanwhile.
use super::*;
use crate::progress::Progress;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::thread::JoinHandle;

/// What to make of a program.
pub(super) struct Order {
    pub program: Arc<Program>,
    /// Cells along the longest side of a box around one copy of each object.
    pub resolution: u32,
    /// The longest side of the texture to bake into, in texels.
    pub side: u32,
    pub task: Task,
}

pub(super) enum Task {
    /// The buffers that the mesh view draws.
    Show,
    /// A file.
    Export {
        out: PathBuf,
        grade: Grade,
        keep_images: bool,
    },
}

/// The objects for the mesh view, and what they came to, in words.
pub(super) struct Shown {
    pub mesh: Option<MeshBuffers>,
    pub meshed: String,
    pub baked: String,
}

pub(super) enum Made {
    Shown(Result<Shown, String>),
    Exported(Result<String, String>),
}

/// The objects of the last program that was meshed. Baking them again, or
/// exporting what is shown, needs no meshing.
struct Kept {
    program: Arc<Program>,
    resolution: u32,
    pieces: Vec<Meshed>,
    summary: String,
}

/// What the thread works with.
struct Bench {
    field: field::Field,
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// The pipeline that lights the mesh, and the Grade it reads.
    lit: wgpu::RenderPipeline,
    grade: wgpu::Buffer,
    kept: Option<Kept>,
}

impl Bench {
    /// The objects of the program, meshed now unless they are the last ones.
    fn pieces(&mut self, order: &Order) -> Result<&Kept, String> {
        let same = |kept: &Kept| {
            Arc::ptr_eq(&kept.program, &order.program) && kept.resolution == order.resolution
        };
        if self.kept.as_ref().is_some_and(same) {
            self.field.progress.start_at(MESHING);
        } else {
            let started = Instant::now();
            let (device, queue) = (&self.device, &self.queue);
            let pieces = pieces(&self.field, device, queue, &order.program, order.resolution)?;
            let triangles = |(mesh, _): &Meshed| mesh.indices.len() / 3;
            let drawn = |m: &Meshed| triangles(m) * m.1.len();
            let summary = format!(
                "{} triangles meshed in {:.0?}, {} drawn",
                pieces.iter().map(triangles).sum::<usize>(),
                started.elapsed(),
                pieces.iter().map(drawn).sum::<usize>()
            );
            self.kept = Some(Kept {
                program: order.program.clone(),
                resolution: order.resolution,
                pieces,
                summary,
            });
        }
        self.kept.as_ref().ok_or("There is no mesh".into())
    }

    fn show(&mut self, order: &Order) -> Result<Shown, String> {
        self.pieces(order)?;
        let kept = self.kept.as_ref().ok_or("There is no mesh")?;
        let (field, device, queue) = (&self.field, &self.device, &self.queue);
        let (program, side) = (&order.program, order.side);
        let baked = Baked::new(field, device, queue, program, &kept.pieces, side, true)?;
        field.progress.step("sending to the GPU", 0.95, 1.0)?;
        Ok(Shown {
            mesh: mesh_buffers(device, queue, &self.lit, &baked, &self.grade),
            meshed: kept.summary.clone(),
            baked: baked.summary,
        })
    }

    fn export(
        &mut self,
        order: &Order,
        out: &std::path::Path,
        grade: Grade,
        keep_images: bool,
    ) -> Result<String, String> {
        self.pieces(order)?;
        let kept = self.kept.as_ref().ok_or("There is no mesh")?;
        let skinned = skinned(
            &self.field,
            &self.device,
            &self.queue,
            &order.program,
            &kept.pieces,
            order.side,
            grade,
            keep_images,
        )?;
        self.field.progress.step("writing the file", 0.95, 1.0)?;
        crate::export(out, &skinned)
    }
}

type Ticket = Arc<Progress>;

/// The window's end of the thread. Orders are done one after the other.
pub(super) struct Worker {
    /// None only while the thread is told to end.
    orders: Option<Sender<(Order, Ticket)>>,
    made: Receiver<(Made, Ticket)>,
    thread: Option<JoinHandle<()>>,
    /// The orders that are not done yet.
    showing: Option<Ticket>,
    exporting: Option<Ticket>,
}

impl Worker {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        lit: &wgpu::RenderPipeline,
        grade: &wgpu::Buffer,
    ) -> std::io::Result<Self> {
        let mut bench = Bench {
            field: field::Field::new(device),
            device: device.clone(),
            queue: queue.clone(),
            lit: lit.clone(),
            grade: grade.clone(),
            kept: None,
        };
        let (orders, ordered) = channel::<(Order, Ticket)>();
        let (sender, made) = channel();
        let work = move || {
            for (order, ticket) in ordered {
                if ticket.stopped() {
                    continue;
                }
                bench.field.progress = ticket.clone();
                let made = match &order.task {
                    Task::Show => Made::Shown(bench.show(&order)),
                    Task::Export {
                        out,
                        grade,
                        keep_images,
                    } => Made::Exported(bench.export(&order, out, *grade, *keep_images)),
                };
                if sender.send((made, ticket)).is_err() {
                    break;
                }
            }
        };
        Ok(Self {
            orders: Some(orders),
            made,
            thread: Some(
                std::thread::Builder::new()
                    .name("mesher".into())
                    .spawn(work)?,
            ),
            showing: None,
            exporting: None,
        })
    }

    /// Adds an order. One for the mesh view takes the place of the last one.
    pub fn order(&mut self, order: Order) {
        let ticket = Ticket::default();
        match order.task {
            Task::Show => {
                self.stop_showing();
                self.showing = Some(ticket.clone());
            }
            Task::Export { .. } => self.exporting = Some(ticket.clone()),
        }
        if let Some(orders) = &self.orders {
            // If the thread is gone, `next` finds out.
            let _ = orders.send((order, ticket));
        }
    }

    /// Drops the order for the mesh view, if there is one.
    pub fn stop_showing(&mut self) {
        if let Some(ticket) = self.showing.take() {
            ticket.stop();
        }
    }

    /// Makes the thread leave the GPU alone, or go on.
    pub fn hold(&self, held: bool) {
        for ticket in [&self.showing, &self.exporting].into_iter().flatten() {
            ticket.hold(held);
        }
    }

    /// How far the orders for the mesh view and for an export are.
    pub fn progress(&self) -> [Option<(&'static str, f32)>; 2] {
        [&self.showing, &self.exporting].map(|ticket| ticket.as_ref().map(|t| t.now()))
    }

    /// The next thing that was made, if there is one. What was made for an
    /// order that has been dropped is dropped too.
    pub fn next(&mut self) -> Option<Made> {
        loop {
            match self.made.try_recv() {
                Ok((made, ticket)) => {
                    let place = match made {
                        Made::Shown(_) => &mut self.showing,
                        Made::Exported(_) => &mut self.exporting,
                    };
                    if place.as_ref().is_some_and(|t| Arc::ptr_eq(t, &ticket)) {
                        *place = None;
                        return Some(made);
                    }
                }
                Err(TryRecvError::Empty) => return None,
                // The thread panicked.
                Err(TryRecvError::Disconnected) => {
                    let gone = "The mesher crashed. The console says why. Restart the viewer.";
                    if self.showing.take().is_some() {
                        return Some(Made::Shown(Err(gone.into())));
                    }
                    self.exporting.take()?;
                    return Some(Made::Exported(Err(gone.into())));
                }
            }
        }
    }
}

impl Drop for Worker {
    /// Waits for the thread, so that it is not cut off while it writes a file.
    fn drop(&mut self) {
        for ticket in [&self.showing, &self.exporting].into_iter().flatten() {
            ticket.stop();
        }
        self.orders = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
