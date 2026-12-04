//! During a navigation gesture Metal can run out of compositor drawables.
//! Request one on a window-owned worker. A pending request is reused by
//! the next input frame; the final frame, captures and picks still present.
use std::sync::{mpsc, Arc};
type Frame = Result<wgpu::SurfaceTexture, wgpu::SurfaceError>;

pub(super) struct Acquisition {
    request: Option<mpsc::Sender<()>>,
    frames: mpsc::Receiver<Frame>,
    worker: Option<std::thread::JoinHandle<()>>,
    pending: bool,
}

impl Acquisition {
    pub fn new(surface: Arc<wgpu::Surface<'static>>, device: wgpu::Device) -> std::io::Result<Self> {
        let (request, work) = mpsc::channel();
        let (send, frames) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("surface drawable".into())
            .spawn(move || {
                while work.recv().is_ok() {
                    // Metal may release many staging buffers while polling a
                    // completed scene upload, even with Maintain::Poll.
                    device.poll(wgpu::Maintain::Poll);
                    if send.send(surface.get_current_texture()).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            request: Some(request),
            frames,
            worker: Some(worker),
            pending: false,
        })
    }

    pub fn request(&mut self) {
        if !self.pending {
            self.pending = self.request.as_ref().is_some_and(|sender| sender.send(()).is_ok());
        }
    }

    pub fn pending(&self) -> bool {
        self.pending
    }

    pub fn poll(&mut self) -> Option<Frame> {
        let frame = self.frames.try_recv().ok()?;
        self.pending = false;
        Some(frame)
    }

    pub fn finish(&mut self) -> Option<Frame> {
        if !self.pending {
            return None;
        }
        self.pending = false;
        self.frames.recv().ok()
    }
}
impl Drop for Acquisition {
    fn drop(&mut self) {
        self.request.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
