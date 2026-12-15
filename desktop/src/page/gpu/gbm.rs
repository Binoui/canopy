use std::ffi::c_void;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::ptr::NonNull;

#[link(name = "gbm")]
unsafe extern "C" {
    fn gbm_create_device(fd: i32) -> *mut c_void;
    fn gbm_device_destroy(device: *mut c_void);
    fn gbm_bo_create(
        device: *mut c_void,
        width: u32,
        height: u32,
        format: u32,
        flags: u32,
    ) -> *mut c_void;
    fn gbm_bo_destroy(bo: *mut c_void);
    fn gbm_bo_get_plane_count(bo: *mut c_void) -> i32;
    fn gbm_bo_get_modifier(bo: *mut c_void) -> u64;
    fn gbm_bo_get_stride(bo: *mut c_void) -> u32;
    fn gbm_bo_get_offset(bo: *mut c_void, plane: i32) -> u32;
    fn gbm_bo_get_fd(bo: *mut c_void) -> i32;
}

pub(super) struct Allocator {
    device: NonNull<c_void>,
    _node: File,
}

impl Drop for Allocator {
    fn drop(&mut self) {
        // SAFETY: the render node stays open until after gbm_device_destroy.
        unsafe { gbm_device_destroy(self.device.as_ptr()) };
    }
}

pub(super) struct Plane {
    pub fd: OwnedFd,
    pub stride: u32,
    pub offset: u32,
    pub modifier: u64,
}

impl Allocator {
    pub fn open(minor: i64) -> io::Result<Self> {
        let node = File::options()
            .read(true)
            .write(true)
            .open(format!("/dev/dri/renderD{minor}"))?;
        // SAFETY: the file outlives the GBM device.
        let device = NonNull::new(unsafe { gbm_create_device(node.as_raw_fd()) })
            .ok_or_else(io::Error::last_os_error)?;
        Ok(Self {
            device,
            _node: node,
        })
    }

    pub fn allocate(&self, width: u32, height: u32) -> io::Result<Plane> {
        const ARGB8888: u32 = u32::from_le_bytes(*b"AR24");
        const RENDERING: u32 = 1 << 2;
        // SAFETY: all queries use a live BO. Its exported descriptor retains the allocation independently.
        unsafe {
            let bo = gbm_bo_create(self.device.as_ptr(), width, height, ARGB8888, RENDERING);
            if bo.is_null() {
                return Err(io::Error::last_os_error());
            }
            if gbm_bo_get_plane_count(bo) != 1 {
                gbm_bo_destroy(bo);
                return Err(io::Error::other("expected a single-plane GBM image"));
            }
            let stride = gbm_bo_get_stride(bo);
            let offset = gbm_bo_get_offset(bo, 0);
            let modifier = gbm_bo_get_modifier(bo);
            let fd = gbm_bo_get_fd(bo);
            gbm_bo_destroy(bo);
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Plane {
                fd: OwnedFd::from_raw_fd(fd),
                stride,
                offset,
                modifier,
            })
        }
    }
}
