use std::sync::Arc;

use crate::apps::AppUninstallCoordinator;
use crate::cleanup::CleanupCoordinator;
use crate::db::Database;
use crate::logging::BoundedLogger;
use crate::monitor::MonitorCoordinator;
use crate::platform::{DriveProvider, SingleInstanceHandle};
use crate::scanner::ScanCoordinator;
use crate::summary::SummaryCoordinator;

#[derive(Clone)]
pub struct AppState {
    pub db: Arc<Database>,
    pub drives: Arc<dyn DriveProvider>,
    pub scanner: Arc<ScanCoordinator>,
    pub monitor: Arc<MonitorCoordinator>,
    pub cleanup: Arc<CleanupCoordinator>,
    pub apps: Arc<AppUninstallCoordinator>,
    pub summary: Arc<SummaryCoordinator>,
    pub instance_guard: Arc<dyn SingleInstanceHandle>,
    pub logger: Arc<BoundedLogger>,
}

impl AppState {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        db: Arc<Database>,
        drives: Arc<dyn DriveProvider>,
        scanner: Arc<ScanCoordinator>,
        monitor: Arc<MonitorCoordinator>,
        cleanup: Arc<CleanupCoordinator>,
        apps: Arc<AppUninstallCoordinator>,
        summary: Arc<SummaryCoordinator>,
        instance_guard: Arc<dyn SingleInstanceHandle>,
        logger: Arc<BoundedLogger>,
    ) -> Self {
        Self {
            db,
            drives,
            scanner,
            monitor,
            cleanup,
            apps,
            summary,
            instance_guard,
            logger,
        }
    }
}
