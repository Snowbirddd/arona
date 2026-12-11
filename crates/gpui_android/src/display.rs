use gpui::{Bounds, DisplayId, Pixels, PlatformDisplay};
use std::time::Duration;
use uuid::Uuid;

#[derive(Debug)]
pub(crate) struct AndroidDisplay {
    pub bounds: Bounds<Pixels>,
    pub refresh_hz: f32,
}

impl PlatformDisplay for AndroidDisplay {
    fn id(&self) -> DisplayId {
        DisplayId::new(1)
    }
    fn uuid(&self) -> anyhow::Result<Uuid> {
        Ok(Uuid::from_u128(1))
    }
    fn bounds(&self) -> Bounds<Pixels> {
        self.bounds
    }
    fn refresh_interval(&self) -> Option<Duration> {
        Some(Duration::from_secs_f32(1.0 / self.refresh_hz.max(1.0)))
    }
}
