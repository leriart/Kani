//! Hand-written raw Wayland proxies for protocols absent from the workspace
//! `wayland-protocols` 0.32 crate.
//!
//! `wayland-protocols` 0.32 ships `zwp_input_method_v1` (unstable v1) but not
//! `zwp_input_method_v2` / `zwp_input_method_manager_v2`, and it does not ship
//! the Hyprland global-shortcuts protocol at all. Both are required by real
//! compositors (including KWin 6.x, which gained Hyprland global shortcuts
//! support) and by the reference Quickshell types. Rather than adding a
//! dependency (the workspace forbids new crates), the small wire surface of
//! those protocols is implemented here directly on top of `wayland-client`'s
//! `Proxy` trait, mirroring the code `wayland-scanner` generates.
//!
//! Each interface carries a real C `wl_interface` (built in Rust exactly like
//! `wayland-scanner`'s interface generation) so creation works on both the
//! `rs` backend and the `client_system` (libwayland) backend Kani actually
//! links: the sys backend marshals constructor requests through
//! `wl_proxy_marshal_array_constructor_versioned` with the child `wl_interface`
//! pointer, and dispatches events using the stored `Interface` description.
//!
//! Wire layouts (opcode order is significant):
//!
//! `zwp_input_method_manager_v2` (v1): requests `get_input_method(new_id
//! zwp_input_method_v2, seat)`, `destroy`; no events.
//!
//! `zwp_input_method_v2`: requests `commit_string(s)`,
//! `set_preedit_string(s,i,i)`, `delete_surrounding_text(u,u)`, `commit(u)`,
//! `get_input_popup_surface(n zwp_input_popup_surface_v2, o wl_surface)`,
//! `grab_keyboard(n zwp_input_method_keyboard_grab_v2)`, `destroy`;
//! events `activate`, `deactivate`, `surrounding_text(s,u,u)`,
//! `text_change_cause(u)`, `content_type(u,u)`, `done`, `unavailable`.
//! Note `done` carries no serial argument: the commit serial is the running
//! count of `done` events (see [`crate::ime::InputMethodState`]).
//!
//! `zwp_input_popup_surface_v2`: request `destroy`; event
//! `text_input_rectangle(i,i,i,i)`.
//!
//! `zwp_input_method_keyboard_grab_v2`: request `release`; events
//! `keymap(u,h,u)`, `key(u,u,u,u)`, `modifiers(u,u,u,u,u)`,
//! `repeat_info(i,i)`.
//!
//! `hyprland_global_shortcuts_manager_v1` (v1): requests
//! `register_shortcut(n hyprland_global_shortcut_v1, s id, s app_id,
//! s description, s trigger_description)`, `destroy`; no events.
//!
//! `hyprland_global_shortcut_v1`: request `destroy`; events
//! `pressed(u,u,u)`, `released(u,u,u)` (seconds hi/lo + nanoseconds).

use std::ffi::CString;
use std::os::unix::io::{BorrowedFd, OwnedFd};
use std::sync::Arc;

use wayland_client::backend::protocol::{
    wl_interface, wl_message, AllowNull, Argument, ArgumentType, Interface, Message, MessageDesc,
};
use wayland_client::backend::smallvec::SmallVec;
use wayland_client::backend::{InvalidId, ObjectData, ObjectId, WeakBackend};
use wayland_client::protocol::wl_seat;
use wayland_client::protocol::wl_surface;
use wayland_client::{Connection, DispatchError, Proxy, Weak};

/// `wl_interface`/`wl_message` tables contain raw C pointers; wrap them so
/// they can live in `static`s (same trick `wayland-scanner` uses).
struct SyncWrapper<T>(T);
unsafe impl<T> Sync for SyncWrapper<T> {}
unsafe impl<T> Send for SyncWrapper<T> {}

const fn msg_desc(
    name: &'static str,
    signature: &'static [ArgumentType],
    is_destructor: bool,
    child_interface: Option<&'static Interface>,
    arg_interfaces: &'static [&'static Interface],
) -> MessageDesc {
    MessageDesc {
        name,
        signature,
        since: 1,
        is_destructor,
        child_interface,
        arg_interfaces,
    }
}

const fn c_msg(
    name: &'static str,
    signature: &'static str,
    types: *const *const wl_interface,
) -> wl_message {
    wl_message {
        name: name.as_ptr() as *const std::os::raw::c_char,
        signature: signature.as_ptr() as *const std::os::raw::c_char,
        types,
    }
}

const fn iface(
    name: &'static str,
    version: u32,
    requests: &'static [MessageDesc],
    events: &'static [MessageDesc],
    c_ptr: Option<&'static wl_interface>,
) -> Interface {
    Interface {
        name,
        version,
        requests,
        events,
        c_ptr,
    }
}

fn take_str(args: &mut impl Iterator<Item = Argument<ObjectId, OwnedFd>>) -> Option<String> {
    match args.next()? {
        Argument::Str(Some(text)) => Some(String::from_utf8_lossy(text.as_bytes()).into_owned()),
        Argument::Str(None) => Some(String::new()),
        _ => None,
    }
}

fn take_uint(args: &mut impl Iterator<Item = Argument<ObjectId, OwnedFd>>) -> Option<u32> {
    match args.next()? {
        Argument::Uint(value) => Some(value),
        _ => None,
    }
}

fn take_int(args: &mut impl Iterator<Item = Argument<ObjectId, OwnedFd>>) -> Option<i32> {
    match args.next()? {
        Argument::Int(value) => Some(value),
        _ => None,
    }
}

fn str_arg<'a>(text: String) -> Argument<ObjectId, BorrowedFd<'a>> {
    match CString::new(text) {
        Ok(text) => Argument::Str(Some(Box::new(text))),
        Err(_) => Argument::Str(Some(Box::new(CString::new("").unwrap()))),
    }
}

fn uint_arg<'a>(value: u32) -> Argument<ObjectId, BorrowedFd<'a>> {
    Argument::Uint(value)
}

fn int_arg<'a>(value: i32) -> Argument<ObjectId, BorrowedFd<'a>> {
    Argument::Int(value)
}

fn object_arg<'a, I: Proxy>(proxy: &I) -> Argument<ObjectId, BorrowedFd<'a>> {
    Argument::Object(proxy.id())
}

fn new_id_arg<'a>() -> Argument<ObjectId, BorrowedFd<'a>> {
    Argument::NewId(ObjectId::null())
}

fn collect<'a>(
    args: Vec<Argument<ObjectId, BorrowedFd<'a>>>,
) -> SmallVec<[Argument<ObjectId, BorrowedFd<'a>>; 4]> {
    args.into_iter().collect()
}

fn bad_message<I: Proxy>(sender: ObjectId, opcode: u16) -> DispatchError {
    DispatchError::BadMessage {
        sender_id: sender,
        interface: I::interface().name,
        opcode,
    }
}

trait RawParts: Proxy {
    fn from_parts(
        id: ObjectId,
        version: u32,
        data: Option<Arc<dyn ObjectData>>,
        backend: WeakBackend,
    ) -> Self;
}

fn from_id<I: RawParts>(conn: &Connection, id: ObjectId) -> Result<I, InvalidId> {
    if !wayland_client::backend::protocol::same_interface(id.interface(), I::interface())
        && !id.is_null()
    {
        return Err(InvalidId);
    }
    let version = conn
        .object_info(id.clone())
        .map(|info| info.version)
        .unwrap_or(0);
    let data = conn.get_object_data(id.clone()).ok();
    let backend = conn.backend().downgrade();
    Ok(I::from_parts(id, version, data, backend))
}

trait RawParse: Proxy {
    fn parse(
        args: &mut impl Iterator<Item = Argument<ObjectId, OwnedFd>>,
        opcode: u16,
    ) -> Option<<Self as Proxy>::Event>;
}

trait RawWrite<'a>: Proxy {
    fn write(
        &self,
        conn: &Connection,
        req: Self::Request<'a>,
    ) -> Result<
        (
            Message<ObjectId, BorrowedFd<'a>>,
            Option<(&'static Interface, u32)>,
        ),
        InvalidId,
    >;
}

macro_rules! raw_struct {
    (pub struct $name:ident) => {
        #[derive(Debug, Clone)]
        pub struct $name {
            id: ObjectId,
            version: u32,
            data: Option<Arc<dyn ObjectData>>,
            backend: WeakBackend,
        }

        impl std::cmp::PartialEq for $name {
            fn eq(&self, other: &Self) -> bool {
                self.id == other.id
            }
        }
        impl std::cmp::Eq for $name {}
        impl std::hash::Hash for $name {
            fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
                self.id.hash(state);
            }
        }
        impl std::borrow::Borrow<ObjectId> for $name {
            fn borrow(&self) -> &ObjectId {
                &self.id
            }
        }
        impl PartialEq<Weak<$name>> for $name {
            fn eq(&self, other: &Weak<$name>) -> bool {
                self.id == other.id()
            }
        }
    };
}

macro_rules! proxy_common {
    ($name:ident, $request_ty:ty, $event:ident, $iface:expr) => {
        impl RawParts for $name {
            fn from_parts(
                id: ObjectId,
                version: u32,
                data: Option<Arc<dyn ObjectData>>,
                backend: WeakBackend,
            ) -> Self {
                Self {
                    id,
                    version,
                    data,
                    backend,
                }
            }
        }

        impl Proxy for $name {
            type Request<'request> = $request_ty;
            type Event = $event;

            fn interface() -> &'static Interface {
                $iface
            }

            fn id(&self) -> ObjectId {
                self.id.clone()
            }

            fn version(&self) -> u32 {
                self.version
            }

            fn data<U: Send + Sync + 'static>(&self) -> Option<&U> {
                self.data
                    .as_ref()
                    .and_then(|arc| arc.data_as_any().downcast_ref::<U>())
            }

            fn object_data(&self) -> Option<&Arc<dyn ObjectData>> {
                self.data.as_ref()
            }

            fn backend(&self) -> &WeakBackend {
                &self.backend
            }

            fn send_request(&self, req: Self::Request<'_>) -> Result<(), InvalidId> {
                let conn = Connection::from_backend(self.backend.upgrade().ok_or(InvalidId)?);
                let id = conn.send_request(self, req, None)?;
                debug_assert!(id.is_null());
                Ok(())
            }

            fn send_constructor<I: Proxy>(
                &self,
                req: Self::Request<'_>,
                data: Arc<dyn ObjectData>,
            ) -> Result<I, InvalidId> {
                let conn = Connection::from_backend(self.backend.upgrade().ok_or(InvalidId)?);
                let id = conn.send_request(self, req, Some(data))?;
                Proxy::from_id(&conn, id)
            }

            fn from_id(conn: &Connection, id: ObjectId) -> Result<Self, InvalidId> {
                crate::raw::from_id::<Self>(conn, id)
            }

            fn inert(backend: WeakBackend) -> Self {
                Self {
                    id: ObjectId::null(),
                    data: None,
                    version: 0,
                    backend,
                }
            }

            fn parse_event(
                conn: &Connection,
                msg: Message<ObjectId, OwnedFd>,
            ) -> Result<(Self, Self::Event), DispatchError> {
                let me = Self::from_id(conn, msg.sender_id.clone()).unwrap();
                let opcode = msg.opcode;
                let sender = msg.sender_id.clone();
                let mut arg_iter = msg.args.into_iter();
                match <Self as crate::raw::RawParse>::parse(&mut arg_iter, opcode) {
                    Some(event) => Ok((me, event)),
                    None => Err(crate::raw::bad_message::<Self>(sender, opcode)),
                }
            }

            fn write_request<'a>(
                &self,
                conn: &Connection,
                req: Self::Request<'a>,
            ) -> Result<
                (
                    Message<ObjectId, BorrowedFd<'a>>,
                    Option<(&'static Interface, u32)>,
                ),
                InvalidId,
            > {
                <Self as crate::raw::RawWrite<'a>>::write(self, conn, req)
            }
        }
    };
}

pub mod input_method {
    use super::*;

    // -- C interface tables ----------------------------------------------------

    /// Shared all-null types array for messages without object arguments
    /// (mirrors `wayland-scanner` output; libwayland only consults types
    /// for object/new_id arguments).
    static TYPES_NULL: SyncWrapper<[*const wl_interface; 5]> = SyncWrapper([std::ptr::null(); 5]);

    static IM_GET_POPUP_TYPES: SyncWrapper<[*const wl_interface; 2]> = SyncWrapper([
        &ZWP_INPUT_POPUP_SURFACE_V2_C.0 as *const wl_interface,
        &wayland_client::protocol::__interfaces::wl_surface_interface as *const wl_interface,
    ]);
    static IM_GRAB_TYPES: SyncWrapper<[*const wl_interface; 1]> =
        SyncWrapper([&ZWP_INPUT_METHOD_KEYBOARD_GRAB_V2_C.0 as *const wl_interface]);

    static ZWP_INPUT_METHOD_V2_REQUESTS_C: SyncWrapper<[wl_message; 7]> = SyncWrapper([
        c_msg(
            concat!("commit_string", "\0"),
            concat!("s", "\0"),
            TYPES_NULL.0.as_ptr(),
        ),
        c_msg(
            concat!("set_preedit_string", "\0"),
            concat!("sii", "\0"),
            TYPES_NULL.0.as_ptr(),
        ),
        c_msg(
            concat!("delete_surrounding_text", "\0"),
            concat!("uu", "\0"),
            TYPES_NULL.0.as_ptr(),
        ),
        c_msg(
            concat!("commit", "\0"),
            concat!("u", "\0"),
            TYPES_NULL.0.as_ptr(),
        ),
        c_msg(
            concat!("get_input_popup_surface", "\0"),
            concat!("no", "\0"),
            IM_GET_POPUP_TYPES.0.as_ptr(),
        ),
        c_msg(
            concat!("grab_keyboard", "\0"),
            concat!("n", "\0"),
            IM_GRAB_TYPES.0.as_ptr(),
        ),
        c_msg(
            concat!("destroy", "\0"),
            concat!("\0"),
            TYPES_NULL.0.as_ptr(),
        ),
    ]);
    static ZWP_INPUT_METHOD_V2_EVENTS_C: SyncWrapper<[wl_message; 7]> = SyncWrapper([
        c_msg(
            concat!("activate", "\0"),
            concat!("\0"),
            TYPES_NULL.0.as_ptr(),
        ),
        c_msg(
            concat!("deactivate", "\0"),
            concat!("\0"),
            TYPES_NULL.0.as_ptr(),
        ),
        c_msg(
            concat!("surrounding_text", "\0"),
            concat!("suu", "\0"),
            TYPES_NULL.0.as_ptr(),
        ),
        c_msg(
            concat!("text_change_cause", "\0"),
            concat!("u", "\0"),
            TYPES_NULL.0.as_ptr(),
        ),
        c_msg(
            concat!("content_type", "\0"),
            concat!("uu", "\0"),
            TYPES_NULL.0.as_ptr(),
        ),
        c_msg(concat!("done", "\0"), concat!("\0"), TYPES_NULL.0.as_ptr()),
        c_msg(
            concat!("unavailable", "\0"),
            concat!("\0"),
            TYPES_NULL.0.as_ptr(),
        ),
    ]);
    pub static ZWP_INPUT_METHOD_V2_C: SyncWrapper<wl_interface> = SyncWrapper(wl_interface {
        name: concat!("zwp_input_method_v2", "\0").as_ptr() as *const std::os::raw::c_char,
        version: 1,
        request_count: 7,
        requests: ZWP_INPUT_METHOD_V2_REQUESTS_C.0.as_ptr(),
        event_count: 7,
        events: ZWP_INPUT_METHOD_V2_EVENTS_C.0.as_ptr(),
    });

    static ZWP_INPUT_POPUP_SURFACE_V2_REQUESTS_C: SyncWrapper<[wl_message; 1]> =
        SyncWrapper([c_msg(
            concat!("destroy", "\0"),
            concat!("\0"),
            TYPES_NULL.0.as_ptr(),
        )]);
    static ZWP_INPUT_POPUP_SURFACE_V2_EVENTS_C: SyncWrapper<[wl_message; 1]> =
        SyncWrapper([c_msg(
            concat!("text_input_rectangle", "\0"),
            concat!("iiii", "\0"),
            TYPES_NULL.0.as_ptr(),
        )]);
    pub static ZWP_INPUT_POPUP_SURFACE_V2_C: SyncWrapper<wl_interface> =
        SyncWrapper(wl_interface {
            name: concat!("zwp_input_popup_surface_v2", "\0").as_ptr()
                as *const std::os::raw::c_char,
            version: 1,
            request_count: 1,
            requests: ZWP_INPUT_POPUP_SURFACE_V2_REQUESTS_C.0.as_ptr(),
            event_count: 1,
            events: ZWP_INPUT_POPUP_SURFACE_V2_EVENTS_C.0.as_ptr(),
        });

    static ZWP_INPUT_METHOD_KEYBOARD_GRAB_V2_REQUESTS_C: SyncWrapper<[wl_message; 1]> =
        SyncWrapper([c_msg(
            concat!("release", "\0"),
            concat!("\0"),
            TYPES_NULL.0.as_ptr(),
        )]);
    static ZWP_INPUT_METHOD_KEYBOARD_GRAB_V2_EVENTS_C: SyncWrapper<[wl_message; 4]> =
        SyncWrapper([
            c_msg(
                concat!("keymap", "\0"),
                concat!("uhu", "\0"),
                TYPES_NULL.0.as_ptr(),
            ),
            c_msg(
                concat!("key", "\0"),
                concat!("uuuu", "\0"),
                TYPES_NULL.0.as_ptr(),
            ),
            c_msg(
                concat!("modifiers", "\0"),
                concat!("uuuuu", "\0"),
                TYPES_NULL.0.as_ptr(),
            ),
            c_msg(
                concat!("repeat_info", "\0"),
                concat!("ii", "\0"),
                TYPES_NULL.0.as_ptr(),
            ),
        ]);
    pub static ZWP_INPUT_METHOD_KEYBOARD_GRAB_V2_C: SyncWrapper<wl_interface> =
        SyncWrapper(wl_interface {
            name: concat!("zwp_input_method_keyboard_grab_v2", "\0").as_ptr()
                as *const std::os::raw::c_char,
            version: 1,
            request_count: 1,
            requests: ZWP_INPUT_METHOD_KEYBOARD_GRAB_V2_REQUESTS_C.0.as_ptr(),
            event_count: 4,
            events: ZWP_INPUT_METHOD_KEYBOARD_GRAB_V2_EVENTS_C.0.as_ptr(),
        });

    static MANAGER_GET_IM_TYPES: SyncWrapper<[*const wl_interface; 2]> = SyncWrapper([
        &ZWP_INPUT_METHOD_V2_C.0 as *const wl_interface,
        &wayland_client::protocol::__interfaces::wl_seat_interface as *const wl_interface,
    ]);
    static ZWP_INPUT_METHOD_MANAGER_V2_REQUESTS_C: SyncWrapper<[wl_message; 2]> = SyncWrapper([
        c_msg(
            concat!("get_input_method", "\0"),
            concat!("no", "\0"),
            MANAGER_GET_IM_TYPES.0.as_ptr(),
        ),
        c_msg(
            concat!("destroy", "\0"),
            concat!("\0"),
            TYPES_NULL.0.as_ptr(),
        ),
    ]);
    pub static ZWP_INPUT_METHOD_MANAGER_V2_C: SyncWrapper<wl_interface> =
        SyncWrapper(wl_interface {
            name: concat!("zwp_input_method_manager_v2", "\0").as_ptr()
                as *const std::os::raw::c_char,
            version: 1,
            request_count: 2,
            requests: ZWP_INPUT_METHOD_MANAGER_V2_REQUESTS_C.0.as_ptr(),
            event_count: 0,
            events: std::ptr::null(),
        });

    // -- Rust interface descriptions -------------------------------------------

    pub static ZWP_INPUT_METHOD_MANAGER_V2_INTERFACE: Interface = iface(
        "zwp_input_method_manager_v2",
        1,
        &[
            msg_desc(
                "get_input_method",
                &[ArgumentType::NewId, ArgumentType::Object(AllowNull::No)],
                false,
                Some(&ZWP_INPUT_METHOD_V2_INTERFACE),
                &[&wayland_client::protocol::__interfaces::WL_SEAT_INTERFACE],
            ),
            msg_desc("destroy", &[], true, None, &[]),
        ],
        &[],
        Some(&ZWP_INPUT_METHOD_MANAGER_V2_C.0),
    );

    pub static ZWP_INPUT_METHOD_V2_INTERFACE: Interface = iface(
        "zwp_input_method_v2",
        1,
        &[
            msg_desc(
                "commit_string",
                &[ArgumentType::Str(AllowNull::No)],
                false,
                None,
                &[],
            ),
            msg_desc(
                "set_preedit_string",
                &[
                    ArgumentType::Str(AllowNull::No),
                    ArgumentType::Int,
                    ArgumentType::Int,
                ],
                false,
                None,
                &[],
            ),
            msg_desc(
                "delete_surrounding_text",
                &[ArgumentType::Uint, ArgumentType::Uint],
                false,
                None,
                &[],
            ),
            msg_desc("commit", &[ArgumentType::Uint], false, None, &[]),
            msg_desc(
                "get_input_popup_surface",
                &[ArgumentType::NewId, ArgumentType::Object(AllowNull::No)],
                false,
                Some(&ZWP_INPUT_POPUP_SURFACE_V2_INTERFACE),
                &[&wayland_client::protocol::__interfaces::WL_SURFACE_INTERFACE],
            ),
            msg_desc(
                "grab_keyboard",
                &[ArgumentType::NewId],
                false,
                Some(&ZWP_INPUT_METHOD_KEYBOARD_GRAB_V2_INTERFACE),
                &[],
            ),
            msg_desc("destroy", &[], true, None, &[]),
        ],
        &[
            msg_desc("activate", &[], false, None, &[]),
            msg_desc("deactivate", &[], false, None, &[]),
            msg_desc(
                "surrounding_text",
                &[
                    ArgumentType::Str(AllowNull::No),
                    ArgumentType::Uint,
                    ArgumentType::Uint,
                ],
                false,
                None,
                &[],
            ),
            msg_desc("text_change_cause", &[ArgumentType::Uint], false, None, &[]),
            msg_desc(
                "content_type",
                &[ArgumentType::Uint, ArgumentType::Uint],
                false,
                None,
                &[],
            ),
            msg_desc("done", &[], false, None, &[]),
            msg_desc("unavailable", &[], false, None, &[]),
        ],
        Some(&ZWP_INPUT_METHOD_V2_C.0),
    );

    pub static ZWP_INPUT_POPUP_SURFACE_V2_INTERFACE: Interface = iface(
        "zwp_input_popup_surface_v2",
        1,
        &[msg_desc("destroy", &[], true, None, &[])],
        &[msg_desc(
            "text_input_rectangle",
            &[
                ArgumentType::Int,
                ArgumentType::Int,
                ArgumentType::Int,
                ArgumentType::Int,
            ],
            false,
            None,
            &[],
        )],
        Some(&ZWP_INPUT_POPUP_SURFACE_V2_C.0),
    );

    pub static ZWP_INPUT_METHOD_KEYBOARD_GRAB_V2_INTERFACE: Interface = iface(
        "zwp_input_method_keyboard_grab_v2",
        1,
        &[msg_desc("release", &[], true, None, &[])],
        &[
            msg_desc(
                "keymap",
                &[ArgumentType::Uint, ArgumentType::Fd, ArgumentType::Uint],
                false,
                None,
                &[],
            ),
            msg_desc(
                "key",
                &[
                    ArgumentType::Uint,
                    ArgumentType::Uint,
                    ArgumentType::Uint,
                    ArgumentType::Uint,
                ],
                false,
                None,
                &[],
            ),
            msg_desc(
                "modifiers",
                &[
                    ArgumentType::Uint,
                    ArgumentType::Uint,
                    ArgumentType::Uint,
                    ArgumentType::Uint,
                    ArgumentType::Uint,
                ],
                false,
                None,
                &[],
            ),
            msg_desc(
                "repeat_info",
                &[ArgumentType::Int, ArgumentType::Int],
                false,
                None,
                &[],
            ),
        ],
        Some(&ZWP_INPUT_METHOD_KEYBOARD_GRAB_V2_C.0),
    );

    // -- Request / Event enums ---------------------------------------------------

    /// Requests of `zwp_input_method_manager_v2`.
    #[derive(Debug, Clone)]
    pub enum ZwpInputMethodManagerV2Request<'a> {
        GetInputMethod { seat: &'a wl_seat::WlSeat },
        Destroy,
    }

    /// Events of `zwp_input_method_manager_v2` (none).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ZwpInputMethodManagerV2Event {
        __None,
    }

    /// Events of `zwp_input_method_v2`.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum ZwpInputMethodV2Event {
        Activate,
        Deactivate,
        SurroundingText {
            text: String,
            cursor: u32,
            anchor: u32,
        },
        TextChangeCause {
            cause: u32,
        },
        ContentType {
            hint: u32,
            purpose: u32,
        },
        Done,
        Unavailable,
    }

    /// Requests of `zwp_input_method_v2`.
    #[derive(Debug, Clone)]
    pub enum ZwpInputMethodV2Request<'a> {
        CommitString {
            text: String,
        },
        SetPreeditString {
            text: String,
            cursor_begin: i32,
            cursor_end: i32,
        },
        DeleteSurroundingText {
            before_length: u32,
            after_length: u32,
        },
        Commit {
            serial: u32,
        },
        GetInputPopupSurface {
            surface: &'a wl_surface::WlSurface,
        },
        GrabKeyboard,
        Destroy,
    }

    /// Events of `zwp_input_popup_surface_v2`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ZwpInputPopupSurfaceV2Event {
        TextInputRectangle {
            x: i32,
            y: i32,
            width: i32,
            height: i32,
        },
    }

    /// Requests of `zwp_input_popup_surface_v2`.
    #[derive(Debug, Clone, Copy)]
    pub enum ZwpInputPopupSurfaceV2Request {
        Destroy,
    }

    /// Events of `zwp_input_method_keyboard_grab_v2`.
    #[derive(Debug)]
    pub enum ZwpInputMethodKeyboardGrabV2Event {
        Keymap {
            format: u32,
            fd: OwnedFd,
            size: u32,
        },
        Key {
            serial: u32,
            time: u32,
            key: u32,
            state: u32,
        },
        Modifiers {
            serial: u32,
            mods_depressed: u32,
            mods_latched: u32,
            mods_locked: u32,
            group: u32,
        },
        RepeatInfo {
            rate: i32,
            delay: i32,
        },
    }

    /// Requests of `zwp_input_method_keyboard_grab_v2`.
    #[derive(Debug, Clone, Copy)]
    pub enum ZwpInputMethodKeyboardGrabV2Request {
        Release,
    }

    raw_struct!(pub struct ZwpInputMethodManagerV2);
    raw_struct!(pub struct ZwpInputMethodV2);
    raw_struct!(pub struct ZwpInputPopupSurfaceV2);
    raw_struct!(pub struct ZwpInputMethodKeyboardGrabV2);

    proxy_common!(
        ZwpInputMethodManagerV2,
        ZwpInputMethodManagerV2Request<'request>,
        ZwpInputMethodManagerV2Event,
        &ZWP_INPUT_METHOD_MANAGER_V2_INTERFACE
    );
    proxy_common!(
        ZwpInputMethodV2,
        ZwpInputMethodV2Request<'request>,
        ZwpInputMethodV2Event,
        &ZWP_INPUT_METHOD_V2_INTERFACE
    );
    proxy_common!(
        ZwpInputPopupSurfaceV2,
        ZwpInputPopupSurfaceV2Request,
        ZwpInputPopupSurfaceV2Event,
        &ZWP_INPUT_POPUP_SURFACE_V2_INTERFACE
    );
    proxy_common!(
        ZwpInputMethodKeyboardGrabV2,
        ZwpInputMethodKeyboardGrabV2Request,
        ZwpInputMethodKeyboardGrabV2Event,
        &ZWP_INPUT_METHOD_KEYBOARD_GRAB_V2_INTERFACE
    );

    impl RawParse for ZwpInputMethodManagerV2 {
        fn parse(
            _args: &mut impl Iterator<Item = Argument<ObjectId, OwnedFd>>,
            _opcode: u16,
        ) -> Option<<Self as Proxy>::Event> {
            None
        }
    }

    impl RawParse for ZwpInputMethodV2 {
        fn parse(
            args: &mut impl Iterator<Item = Argument<ObjectId, OwnedFd>>,
            opcode: u16,
        ) -> Option<<Self as Proxy>::Event> {
            match opcode {
                0 => Some(ZwpInputMethodV2Event::Activate),
                1 => Some(ZwpInputMethodV2Event::Deactivate),
                2 => Some(ZwpInputMethodV2Event::SurroundingText {
                    text: take_str(args)?,
                    cursor: take_uint(args)?,
                    anchor: take_uint(args)?,
                }),
                3 => Some(ZwpInputMethodV2Event::TextChangeCause {
                    cause: take_uint(args)?,
                }),
                4 => Some(ZwpInputMethodV2Event::ContentType {
                    hint: take_uint(args)?,
                    purpose: take_uint(args)?,
                }),
                5 => Some(ZwpInputMethodV2Event::Done),
                6 => Some(ZwpInputMethodV2Event::Unavailable),
                _ => None,
            }
        }
    }

    impl RawParse for ZwpInputPopupSurfaceV2 {
        fn parse(
            args: &mut impl Iterator<Item = Argument<ObjectId, OwnedFd>>,
            opcode: u16,
        ) -> Option<<Self as Proxy>::Event> {
            match opcode {
                0 => Some(ZwpInputPopupSurfaceV2Event::TextInputRectangle {
                    x: take_int(args)?,
                    y: take_int(args)?,
                    width: take_int(args)?,
                    height: take_int(args)?,
                }),
                _ => None,
            }
        }
    }

    impl RawParse for ZwpInputMethodKeyboardGrabV2 {
        fn parse(
            args: &mut impl Iterator<Item = Argument<ObjectId, OwnedFd>>,
            opcode: u16,
        ) -> Option<<Self as Proxy>::Event> {
            match opcode {
                0 => {
                    let format = take_uint(args)?;
                    let fd = match args.next()? {
                        Argument::Fd(fd) => fd,
                        _ => return None,
                    };
                    let size = take_uint(args)?;
                    Some(ZwpInputMethodKeyboardGrabV2Event::Keymap { format, fd, size })
                }
                1 => Some(ZwpInputMethodKeyboardGrabV2Event::Key {
                    serial: take_uint(args)?,
                    time: take_uint(args)?,
                    key: take_uint(args)?,
                    state: take_uint(args)?,
                }),
                2 => Some(ZwpInputMethodKeyboardGrabV2Event::Modifiers {
                    serial: take_uint(args)?,
                    mods_depressed: take_uint(args)?,
                    mods_latched: take_uint(args)?,
                    mods_locked: take_uint(args)?,
                    group: take_uint(args)?,
                }),
                3 => Some(ZwpInputMethodKeyboardGrabV2Event::RepeatInfo {
                    rate: take_int(args)?,
                    delay: take_int(args)?,
                }),
                _ => None,
            }
        }
    }

    impl<'a> RawWrite<'a> for ZwpInputMethodManagerV2 {
        fn write(
            &self,
            _conn: &Connection,
            req: Self::Request<'a>,
        ) -> Result<
            (
                Message<ObjectId, BorrowedFd<'a>>,
                Option<(&'static Interface, u32)>,
            ),
            InvalidId,
        > {
            match req {
                ZwpInputMethodManagerV2Request::GetInputMethod { seat } => Ok((
                    Message {
                        sender_id: self.id.clone(),
                        opcode: 0,
                        args: collect(vec![new_id_arg(), object_arg(seat)]),
                    },
                    Some((&ZWP_INPUT_METHOD_V2_INTERFACE, self.version)),
                )),
                ZwpInputMethodManagerV2Request::Destroy => Ok((
                    Message {
                        sender_id: self.id.clone(),
                        opcode: 1,
                        args: collect(vec![]),
                    },
                    None,
                )),
            }
        }
    }

    impl<'a> RawWrite<'a> for ZwpInputMethodV2 {
        fn write(
            &self,
            _conn: &Connection,
            req: Self::Request<'a>,
        ) -> Result<
            (
                Message<ObjectId, BorrowedFd<'a>>,
                Option<(&'static Interface, u32)>,
            ),
            InvalidId,
        > {
            match req {
                ZwpInputMethodV2Request::CommitString { text } => Ok((
                    Message {
                        sender_id: self.id.clone(),
                        opcode: 0,
                        args: collect(vec![str_arg(text)]),
                    },
                    None,
                )),
                ZwpInputMethodV2Request::SetPreeditString {
                    text,
                    cursor_begin,
                    cursor_end,
                } => Ok((
                    Message {
                        sender_id: self.id.clone(),
                        opcode: 1,
                        args: collect(vec![
                            str_arg(text),
                            int_arg(cursor_begin),
                            int_arg(cursor_end),
                        ]),
                    },
                    None,
                )),
                ZwpInputMethodV2Request::DeleteSurroundingText {
                    before_length,
                    after_length,
                } => Ok((
                    Message {
                        sender_id: self.id.clone(),
                        opcode: 2,
                        args: collect(vec![uint_arg(before_length), uint_arg(after_length)]),
                    },
                    None,
                )),
                ZwpInputMethodV2Request::Commit { serial } => Ok((
                    Message {
                        sender_id: self.id.clone(),
                        opcode: 3,
                        args: collect(vec![uint_arg(serial)]),
                    },
                    None,
                )),
                ZwpInputMethodV2Request::GetInputPopupSurface { surface } => Ok((
                    Message {
                        sender_id: self.id.clone(),
                        opcode: 4,
                        args: collect(vec![new_id_arg(), object_arg(surface)]),
                    },
                    Some((&ZWP_INPUT_POPUP_SURFACE_V2_INTERFACE, self.version)),
                )),
                ZwpInputMethodV2Request::GrabKeyboard => Ok((
                    Message {
                        sender_id: self.id.clone(),
                        opcode: 5,
                        args: collect(vec![new_id_arg()]),
                    },
                    Some((&ZWP_INPUT_METHOD_KEYBOARD_GRAB_V2_INTERFACE, self.version)),
                )),
                ZwpInputMethodV2Request::Destroy => Ok((
                    Message {
                        sender_id: self.id.clone(),
                        opcode: 6,
                        args: collect(vec![]),
                    },
                    None,
                )),
            }
        }
    }

    impl<'a> RawWrite<'a> for ZwpInputPopupSurfaceV2 {
        fn write(
            &self,
            _conn: &Connection,
            req: Self::Request<'a>,
        ) -> Result<
            (
                Message<ObjectId, BorrowedFd<'a>>,
                Option<(&'static Interface, u32)>,
            ),
            InvalidId,
        > {
            match req {
                ZwpInputPopupSurfaceV2Request::Destroy => Ok((
                    Message {
                        sender_id: self.id.clone(),
                        opcode: 0,
                        args: collect(vec![]),
                    },
                    None,
                )),
            }
        }
    }

    impl<'a> RawWrite<'a> for ZwpInputMethodKeyboardGrabV2 {
        fn write(
            &self,
            _conn: &Connection,
            req: Self::Request<'a>,
        ) -> Result<
            (
                Message<ObjectId, BorrowedFd<'a>>,
                Option<(&'static Interface, u32)>,
            ),
            InvalidId,
        > {
            match req {
                ZwpInputMethodKeyboardGrabV2Request::Release => Ok((
                    Message {
                        sender_id: self.id.clone(),
                        opcode: 0,
                        args: collect(vec![]),
                    },
                    None,
                )),
            }
        }
    }

    impl ZwpInputMethodManagerV2 {
        pub fn get_input_method<
            U: Send + Sync + 'static,
            D: wayland_client::Dispatch<ZwpInputMethodV2, U> + 'static,
        >(
            &self,
            seat: &wl_seat::WlSeat,
            qh: &wayland_client::QueueHandle<D>,
            udata: U,
        ) -> ZwpInputMethodV2 {
            self.send_constructor(
                ZwpInputMethodManagerV2Request::GetInputMethod { seat },
                qh.make_data::<ZwpInputMethodV2, U>(udata),
            )
            .unwrap_or_else(|_| Proxy::inert(self.backend.clone()))
        }

        pub fn destroy(&self) {
            let _ = self.send_request(ZwpInputMethodManagerV2Request::Destroy);
        }
    }

    impl ZwpInputMethodV2 {
        pub fn commit_string(&self, text: String) {
            let _ = self.send_request(ZwpInputMethodV2Request::CommitString { text });
        }

        pub fn set_preedit_string(&self, text: String, cursor_begin: i32, cursor_end: i32) {
            let _ = self.send_request(ZwpInputMethodV2Request::SetPreeditString {
                text,
                cursor_begin,
                cursor_end,
            });
        }

        pub fn delete_surrounding_text(&self, before_length: u32, after_length: u32) {
            let _ = self.send_request(ZwpInputMethodV2Request::DeleteSurroundingText {
                before_length,
                after_length,
            });
        }

        pub fn commit(&self, serial: u32) {
            let _ = self.send_request(ZwpInputMethodV2Request::Commit { serial });
        }

        pub fn get_input_popup_surface<
            U: Send + Sync + 'static,
            D: wayland_client::Dispatch<ZwpInputPopupSurfaceV2, U> + 'static,
        >(
            &self,
            surface: &wl_surface::WlSurface,
            qh: &wayland_client::QueueHandle<D>,
            udata: U,
        ) -> ZwpInputPopupSurfaceV2 {
            self.send_constructor(
                ZwpInputMethodV2Request::GetInputPopupSurface { surface },
                qh.make_data::<ZwpInputPopupSurfaceV2, U>(udata),
            )
            .unwrap_or_else(|_| Proxy::inert(self.backend.clone()))
        }

        pub fn grab_keyboard<
            U: Send + Sync + 'static,
            D: wayland_client::Dispatch<ZwpInputMethodKeyboardGrabV2, U> + 'static,
        >(
            &self,
            qh: &wayland_client::QueueHandle<D>,
            udata: U,
        ) -> ZwpInputMethodKeyboardGrabV2 {
            self.send_constructor(
                ZwpInputMethodV2Request::GrabKeyboard,
                qh.make_data::<ZwpInputMethodKeyboardGrabV2, U>(udata),
            )
            .unwrap_or_else(|_| Proxy::inert(self.backend.clone()))
        }

        pub fn destroy(&self) {
            let _ = self.send_request(ZwpInputMethodV2Request::Destroy);
        }
    }

    impl ZwpInputPopupSurfaceV2 {
        pub fn destroy(&self) {
            let _ = self.send_request(ZwpInputPopupSurfaceV2Request::Destroy);
        }
    }

    impl ZwpInputMethodKeyboardGrabV2 {
        pub fn release(&self) {
            let _ = self.send_request(ZwpInputMethodKeyboardGrabV2Request::Release);
        }
    }
}

pub mod global_shortcuts_hypr {
    use super::*;

    static TYPES_NULL: SyncWrapper<[*const wl_interface; 5]> = SyncWrapper([std::ptr::null(); 5]);

    static GS_SHORTCUT_REQUESTS_C: SyncWrapper<[wl_message; 1]> = SyncWrapper([c_msg(
        concat!("destroy", "\0"),
        concat!("\0"),
        TYPES_NULL.0.as_ptr(),
    )]);
    static GS_SHORTCUT_EVENTS_C: SyncWrapper<[wl_message; 2]> = SyncWrapper([
        c_msg(
            concat!("pressed", "\0"),
            concat!("uuu", "\0"),
            TYPES_NULL.0.as_ptr(),
        ),
        c_msg(
            concat!("released", "\0"),
            concat!("uuu", "\0"),
            TYPES_NULL.0.as_ptr(),
        ),
    ]);
    pub static HYPRland_GLOBAL_SHORTCUT_V1_C: SyncWrapper<wl_interface> =
        SyncWrapper(wl_interface {
            name: concat!("hyprland_global_shortcut_v1", "\0").as_ptr()
                as *const std::os::raw::c_char,
            version: 1,
            request_count: 1,
            requests: GS_SHORTCUT_REQUESTS_C.0.as_ptr(),
            event_count: 2,
            events: GS_SHORTCUT_EVENTS_C.0.as_ptr(),
        });

    static GS_REGISTER_TYPES: SyncWrapper<[*const wl_interface; 5]> = SyncWrapper([
        &HYPRland_GLOBAL_SHORTCUT_V1_C.0 as *const wl_interface,
        std::ptr::null(),
        std::ptr::null(),
        std::ptr::null(),
        std::ptr::null(),
    ]);
    static GS_MANAGER_REQUESTS_C: SyncWrapper<[wl_message; 2]> = SyncWrapper([
        c_msg(
            concat!("register_shortcut", "\0"),
            concat!("nssss", "\0"),
            GS_REGISTER_TYPES.0.as_ptr(),
        ),
        c_msg(
            concat!("destroy", "\0"),
            concat!("\0"),
            TYPES_NULL.0.as_ptr(),
        ),
    ]);
    pub static HYPRland_GLOBAL_SHORTCUTS_MANAGER_V1_C: SyncWrapper<wl_interface> =
        SyncWrapper(wl_interface {
            name: concat!("hyprland_global_shortcuts_manager_v1", "\0").as_ptr()
                as *const std::os::raw::c_char,
            version: 1,
            request_count: 2,
            requests: GS_MANAGER_REQUESTS_C.0.as_ptr(),
            event_count: 0,
            events: std::ptr::null(),
        });

    pub static HYPRland_GLOBAL_SHORTCUTS_MANAGER_V1_INTERFACE: Interface = iface(
        "hyprland_global_shortcuts_manager_v1",
        1,
        &[
            msg_desc(
                "register_shortcut",
                &[
                    ArgumentType::NewId,
                    ArgumentType::Str(AllowNull::No),
                    ArgumentType::Str(AllowNull::No),
                    ArgumentType::Str(AllowNull::No),
                    ArgumentType::Str(AllowNull::No),
                ],
                false,
                Some(&HYPRland_GLOBAL_SHORTCUT_V1_INTERFACE),
                &[],
            ),
            msg_desc("destroy", &[], true, None, &[]),
        ],
        &[],
        Some(&HYPRland_GLOBAL_SHORTCUTS_MANAGER_V1_C.0),
    );

    pub static HYPRland_GLOBAL_SHORTCUT_V1_INTERFACE: Interface = iface(
        "hyprland_global_shortcut_v1",
        1,
        &[msg_desc("destroy", &[], true, None, &[])],
        &[
            msg_desc(
                "pressed",
                &[ArgumentType::Uint, ArgumentType::Uint, ArgumentType::Uint],
                false,
                None,
                &[],
            ),
            msg_desc(
                "released",
                &[ArgumentType::Uint, ArgumentType::Uint, ArgumentType::Uint],
                false,
                None,
                &[],
            ),
        ],
        Some(&HYPRland_GLOBAL_SHORTCUT_V1_C.0),
    );

    #[derive(Debug, Clone)]
    pub enum HyprlandGlobalShortcutsManagerV1Request {
        RegisterShortcut {
            id: String,
            app_id: String,
            description: String,
            trigger_description: String,
        },
        Destroy,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum HyprlandGlobalShortcutsManagerV1Event {
        __None,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum HyprlandGlobalShortcutV1Event {
        Pressed {
            tv_sec_hi: u32,
            tv_sec_lo: u32,
            tv_nsec: u32,
        },
        Released {
            tv_sec_hi: u32,
            tv_sec_lo: u32,
            tv_nsec: u32,
        },
    }

    #[derive(Debug, Clone, Copy)]
    pub enum HyprlandGlobalShortcutV1Request {
        Destroy,
    }

    raw_struct!(pub struct HyprlandGlobalShortcutsManagerV1);
    raw_struct!(pub struct HyprlandGlobalShortcutV1);

    proxy_common!(
        HyprlandGlobalShortcutsManagerV1,
        HyprlandGlobalShortcutsManagerV1Request,
        HyprlandGlobalShortcutsManagerV1Event,
        &HYPRland_GLOBAL_SHORTCUTS_MANAGER_V1_INTERFACE
    );
    proxy_common!(
        HyprlandGlobalShortcutV1,
        HyprlandGlobalShortcutV1Request,
        HyprlandGlobalShortcutV1Event,
        &HYPRland_GLOBAL_SHORTCUT_V1_INTERFACE
    );

    impl RawParse for HyprlandGlobalShortcutsManagerV1 {
        fn parse(
            _args: &mut impl Iterator<Item = Argument<ObjectId, OwnedFd>>,
            _opcode: u16,
        ) -> Option<<Self as Proxy>::Event> {
            None
        }
    }

    impl RawParse for HyprlandGlobalShortcutV1 {
        fn parse(
            args: &mut impl Iterator<Item = Argument<ObjectId, OwnedFd>>,
            opcode: u16,
        ) -> Option<<Self as Proxy>::Event> {
            let hi = take_uint(args)?;
            let lo = take_uint(args)?;
            let nsec = take_uint(args)?;
            match opcode {
                0 => Some(HyprlandGlobalShortcutV1Event::Pressed {
                    tv_sec_hi: hi,
                    tv_sec_lo: lo,
                    tv_nsec: nsec,
                }),
                1 => Some(HyprlandGlobalShortcutV1Event::Released {
                    tv_sec_hi: hi,
                    tv_sec_lo: lo,
                    tv_nsec: nsec,
                }),
                _ => None,
            }
        }
    }

    impl<'a> RawWrite<'a> for HyprlandGlobalShortcutsManagerV1 {
        fn write(
            &self,
            _conn: &Connection,
            req: Self::Request<'a>,
        ) -> Result<
            (
                Message<ObjectId, BorrowedFd<'a>>,
                Option<(&'static Interface, u32)>,
            ),
            InvalidId,
        > {
            match req {
                HyprlandGlobalShortcutsManagerV1Request::RegisterShortcut {
                    id,
                    app_id,
                    description,
                    trigger_description,
                } => Ok((
                    Message {
                        sender_id: self.id.clone(),
                        opcode: 0,
                        args: collect(vec![
                            new_id_arg(),
                            str_arg(id),
                            str_arg(app_id),
                            str_arg(description),
                            str_arg(trigger_description),
                        ]),
                    },
                    Some((&HYPRland_GLOBAL_SHORTCUT_V1_INTERFACE, self.version)),
                )),
                HyprlandGlobalShortcutsManagerV1Request::Destroy => Ok((
                    Message {
                        sender_id: self.id.clone(),
                        opcode: 1,
                        args: collect(vec![]),
                    },
                    None,
                )),
            }
        }
    }

    impl<'a> RawWrite<'a> for HyprlandGlobalShortcutV1 {
        fn write(
            &self,
            _conn: &Connection,
            req: Self::Request<'a>,
        ) -> Result<
            (
                Message<ObjectId, BorrowedFd<'a>>,
                Option<(&'static Interface, u32)>,
            ),
            InvalidId,
        > {
            match req {
                HyprlandGlobalShortcutV1Request::Destroy => Ok((
                    Message {
                        sender_id: self.id.clone(),
                        opcode: 0,
                        args: collect(vec![]),
                    },
                    None,
                )),
            }
        }
    }

    impl HyprlandGlobalShortcutsManagerV1 {
        pub fn register_shortcut<
            U: Send + Sync + 'static,
            D: wayland_client::Dispatch<HyprlandGlobalShortcutV1, U> + 'static,
        >(
            &self,
            id: String,
            app_id: String,
            description: String,
            trigger_description: String,
            qh: &wayland_client::QueueHandle<D>,
            udata: U,
        ) -> HyprlandGlobalShortcutV1 {
            self.send_constructor(
                HyprlandGlobalShortcutsManagerV1Request::RegisterShortcut {
                    id,
                    app_id,
                    description,
                    trigger_description,
                },
                qh.make_data::<HyprlandGlobalShortcutV1, U>(udata),
            )
            .unwrap_or_else(|_| Proxy::inert(self.backend.clone()))
        }

        pub fn destroy(&self) {
            let _ = self.send_request(HyprlandGlobalShortcutsManagerV1Request::Destroy);
        }
    }

    impl HyprlandGlobalShortcutV1 {
        pub fn destroy(&self) {
            let _ = self.send_request(HyprlandGlobalShortcutV1Request::Destroy);
        }
    }

    /// Convert a Hyprland shortcut timestamp (sec hi/lo + nsec) to milliseconds.
    pub fn timestamp_ms(tv_sec_hi: u32, tv_sec_lo: u32, tv_nsec: u32) -> u64 {
        let seconds = ((tv_sec_hi as u64) << 32) | tv_sec_lo as u64;
        seconds
            .saturating_mul(1_000)
            .saturating_add((tv_nsec as u64) / 1_000_000)
    }
}

pub use global_shortcuts_hypr::timestamp_ms as global_shortcut_timestamp_ms;
pub use global_shortcuts_hypr::HyprlandGlobalShortcutV1;
pub use global_shortcuts_hypr::HyprlandGlobalShortcutV1Event;
pub use global_shortcuts_hypr::HyprlandGlobalShortcutsManagerV1;
pub use global_shortcuts_hypr::HyprlandGlobalShortcutsManagerV1Event;
pub use input_method::ZwpInputMethodKeyboardGrabV2;
pub use input_method::ZwpInputMethodKeyboardGrabV2Event;
pub use input_method::ZwpInputMethodManagerV2;
pub use input_method::ZwpInputMethodV2;
pub use input_method::ZwpInputMethodV2Event;
pub use input_method::ZwpInputPopupSurfaceV2;
pub use input_method::ZwpInputPopupSurfaceV2Event;

#[cfg(test)]
mod tests {
    use super::global_shortcuts_hypr::*;
    use super::input_method::*;
    use super::*;
    use wayland_client::backend::protocol::Argument as Arg;

    fn parse_im(opcode: u16, args: Vec<Arg<ObjectId, OwnedFd>>) -> Option<ZwpInputMethodV2Event> {
        let mut iter = args.into_iter();
        <ZwpInputMethodV2 as RawParse>::parse(&mut iter, opcode)
    }

    fn parse_gs(
        opcode: u16,
        args: Vec<Arg<ObjectId, OwnedFd>>,
    ) -> Option<HyprlandGlobalShortcutV1Event> {
        let mut iter = args.into_iter();
        <HyprlandGlobalShortcutV1 as RawParse>::parse(&mut iter, opcode)
    }

    #[test]
    fn input_method_event_wire_layout() {
        assert_eq!(parse_im(0, vec![]), Some(ZwpInputMethodV2Event::Activate));
        assert_eq!(parse_im(1, vec![]), Some(ZwpInputMethodV2Event::Deactivate));
        assert_eq!(
            parse_im(
                2,
                vec![
                    Arg::Str(Some(Box::new(CString::new("hello").unwrap()))),
                    Arg::Uint(5),
                    Arg::Uint(5),
                ]
            ),
            Some(ZwpInputMethodV2Event::SurroundingText {
                text: "hello".into(),
                cursor: 5,
                anchor: 5
            })
        );
        assert_eq!(
            parse_im(3, vec![Arg::Uint(1)]),
            Some(ZwpInputMethodV2Event::TextChangeCause { cause: 1 })
        );
        assert_eq!(
            parse_im(4, vec![Arg::Uint(256), Arg::Uint(8)]),
            Some(ZwpInputMethodV2Event::ContentType {
                hint: 256,
                purpose: 8
            })
        );
        assert_eq!(parse_im(5, vec![]), Some(ZwpInputMethodV2Event::Done));
        assert_eq!(
            parse_im(6, vec![]),
            Some(ZwpInputMethodV2Event::Unavailable)
        );
        assert_eq!(parse_im(7, vec![]), None);
    }

    #[test]
    fn global_shortcut_event_wire_layout_and_timestamp() {
        assert_eq!(
            parse_gs(
                0,
                vec![Arg::Uint(0), Arg::Uint(1500), Arg::Uint(250_000_000)]
            ),
            Some(HyprlandGlobalShortcutV1Event::Pressed {
                tv_sec_hi: 0,
                tv_sec_lo: 1500,
                tv_nsec: 250_000_000
            })
        );
        assert_eq!(
            parse_gs(1, vec![Arg::Uint(1), Arg::Uint(0), Arg::Uint(0)]),
            Some(HyprlandGlobalShortcutV1Event::Released {
                tv_sec_hi: 1,
                tv_sec_lo: 0,
                tv_nsec: 0
            })
        );
        assert_eq!(
            global_shortcut_timestamp_ms(0, 1500, 250_000_000),
            1_500_250
        );
        assert_eq!(global_shortcut_timestamp_ms(1, 0, 0), 4_294_967_296_000);
    }

    #[test]
    fn interface_metadata_matches_wire() {
        assert_eq!(ZWP_INPUT_METHOD_V2_INTERFACE.name, "zwp_input_method_v2");
        assert_eq!(ZWP_INPUT_METHOD_V2_INTERFACE.requests.len(), 7);
        assert_eq!(ZWP_INPUT_METHOD_V2_INTERFACE.events.len(), 7);
        assert_eq!(
            ZWP_INPUT_METHOD_V2_INTERFACE.requests[5].name,
            "grab_keyboard"
        );
        assert_eq!(
            ZWP_INPUT_POPUP_SURFACE_V2_INTERFACE.events[0].name,
            "text_input_rectangle"
        );
        assert_eq!(ZWP_INPUT_METHOD_KEYBOARD_GRAB_V2_INTERFACE.events.len(), 4);
        assert_eq!(
            HYPRland_GLOBAL_SHORTCUTS_MANAGER_V1_INTERFACE.name,
            "hyprland_global_shortcuts_manager_v1"
        );
        assert_eq!(HYPRland_GLOBAL_SHORTCUT_V1_INTERFACE.events.len(), 2);
        assert!(ZWP_INPUT_METHOD_V2_INTERFACE.c_ptr.is_some());
        assert!(HYPRland_GLOBAL_SHORTCUTS_MANAGER_V1_INTERFACE
            .c_ptr
            .is_some());
    }
}
