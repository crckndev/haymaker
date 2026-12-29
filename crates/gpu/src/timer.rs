use crate::Result;
use std::collections::VecDeque;
use windows::Win32::Graphics::Direct3D11::*;
use windows::core::BOOL;

struct Sample {
    disjoint: ID3D11Query,
    start: ID3D11Query,
    end: ID3D11Query,
}

/// Measures GPU time of a block of commands without waiting for the GPU.
pub struct GpuTimer {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    pending: VecDeque<Sample>,
    free: Vec<Sample>,
    open: Option<Sample>,
    /// Milliseconds per finished block.
    pub results: Vec<f64>,
}

impl GpuTimer {
    pub fn new(device: &ID3D11Device, context: &ID3D11DeviceContext) -> Self {
        Self {
            device: device.clone(),
            context: context.clone(),
            pending: VecDeque::new(),
            free: Vec::new(),
            open: None,
            results: Vec::new(),
        }
    }

    fn query(&self, kind: D3D11_QUERY) -> Result<ID3D11Query> {
        let desc = D3D11_QUERY_DESC {
            Query: kind,
            MiscFlags: 0,
        };
        let mut query = None;
        unsafe { self.device.CreateQuery(&desc, Some(&mut query))? };
        Ok(query.expect("query"))
    }

    pub fn begin(&mut self) -> Result<()> {
        let sample = match self.free.pop() {
            Some(s) => s,
            None => Sample {
                disjoint: self.query(D3D11_QUERY_TIMESTAMP_DISJOINT)?,
                start: self.query(D3D11_QUERY_TIMESTAMP)?,
                end: self.query(D3D11_QUERY_TIMESTAMP)?,
            },
        };
        unsafe {
            self.context.Begin(&sample.disjoint);
            self.context.End(&sample.start);
        }
        self.open = Some(sample);
        Ok(())
    }

    pub fn end(&mut self) {
        if let Some(sample) = self.open.take() {
            unsafe {
                self.context.End(&sample.end);
                self.context.End(&sample.disjoint);
            }
            self.pending.push_back(sample);
        }
    }

    /// Collects every block the GPU has finished.
    pub fn collect(&mut self) {
        while let Some(sample) = self.pending.front() {
            let mut clock = D3D11_QUERY_DATA_TIMESTAMP_DISJOINT::default();
            let (mut start, mut end) = (0u64, 0u64);
            if !self.read(&sample.disjoint, &mut clock)
                || !self.read(&sample.start, &mut start)
                || !self.read(&sample.end, &mut end)
            {
                break;
            }
            if !clock.Disjoint.as_bool() && clock.Frequency > 0 {
                self.results
                    .push((end.saturating_sub(start)) as f64 * 1000.0 / clock.Frequency as f64);
            }
            self.free.extend(self.pending.pop_front());
        }
    }

    fn read<T: Default>(&self, query: &ID3D11Query, out: &mut T) -> bool {
        // The untouched marker tells "not ready" (S_FALSE) apart from "ready",
        // because the binding reports both as success.
        let mut ready = BOOL(0);
        let flags = D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32;
        let size = size_of::<T>() as u32;
        let hr = unsafe {
            (windows::core::Interface::vtable(&self.context).GetData)(
                windows::core::Interface::as_raw(&self.context),
                windows::core::Interface::as_raw(query),
                (out as *mut T).cast(),
                size,
                flags,
            )
        };
        if hr.0 == 0 {
            ready = BOOL(1);
        }
        ready.as_bool()
    }
}
