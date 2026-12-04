//! The page keeps its last drawing when the user cancels a batch.
use super::*;

impl FrameCache {
    pub(super) fn activity(&mut self, view: &Obj<'_>, pending: bool) -> PyResult<()> {
        let py = view.py();
        if let Some(job) = &self.job {
            if job.bind(py).getattr("cancelled")?.is_truthy()? {
                for (id, _) in self.order.drain(..) {
                    if let Some(frame) = self.frames.get_mut(&id) {
                        frame.paused = true;
                    }
                }
                if let Some(work) = self.active.take() {
                    if let Some(frame) = self.frames.get_mut(&work.id) {
                        frame.paused = true;
                    }
                    if let Some(future) = work.future {
                        future.bind(py).call_method0("cancel")?;
                    }
                }
            }
        }
        if !pending || (self.order.is_empty() && self.active.is_none()) {
            self.started = None;
            if let Some(job) = self.job.take() {
                let kw = PyDict::new(py);
                kw.set_item("announce", false)?;
                job.bind(py).call_method("end", (), Some(&kw))?;
            }
            return Ok(());
        }
        if self.started.get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(1)
            || self.job.is_some()
        {
            return Ok(());
        }
        let win = py
            .import("views.wgpu_ui")?
            .call_method1("_window", (view,))?;
        if win.is_none() || !win.hasattr("_host")? {
            return Ok(());
        }
        let kw = PyDict::new(py);
        kw.set_item("n", self.order.len() + usize::from(self.active.is_some()))?;
        let label = py
            .import("built_core.i18n")?
            .getattr("tr")?
            .call(("Redrawing {n} views",), Some(&kw))?;
        let options = PyDict::new(py);
        // Job.cancel requests a repaint; consume its flag on the window thread.
        let cancel = pyo3::types::PyCFunction::new_closure(py, None, None, |_, _| ())?;
        options.set_item("on_cancel", cancel)?;
        self.job = Some(
            py.import("built_render.chrome_dialogs")?
                .getattr("Job")?
                .call((win, label), Some(&options))?
                .unbind(),
        );
        Ok(())
    }
}
