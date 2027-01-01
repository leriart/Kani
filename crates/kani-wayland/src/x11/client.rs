//! Blocking/bounded pure-Rust X11 wire client over any [`Transport`].

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::X11Error;
use super::extensions::*;
use super::protocol::*;
use super::transport::{DisplayTarget, Transport};

/// Configuration for [`X11Client`]. Tests disable authority lookup while a
/// live connection reads `$XAUTHORITY` / `~/.Xauthority` unless overridden.
#[derive(Debug, Clone)]
pub struct ClientConfig {
    pub auth: Option<X11Auth>,
    pub read_authority: bool,
    pub authority_path: Option<PathBuf>,
    pub display_number: u16,
    pub screen_index: usize,
    pub timeout: Duration,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            auth: None,
            read_authority: true,
            authority_path: None,
            display_number: 0,
            screen_index: 0,
            timeout: Duration::from_secs(3),
        }
    }
}

impl ClientConfig {
    /// Config suitable for injected mock transports and tests: no authority
    /// file is touched.
    pub fn headless() -> Self {
        Self {
            read_authority: false,
            timeout: Duration::from_millis(500),
            ..Self::default()
        }
    }

    pub fn with_auth(mut self, name: impl Into<String>, data: Vec<u8>) -> Self {
        self.auth = Some(X11Auth {
            name: name.into(),
            data,
        });
        self.read_authority = false;
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_screen(mut self, screen: usize) -> Self {
        self.screen_index = screen;
        self
    }
}

/// Connected X11 protocol client with sequence tracking and an injectable
/// transport.
pub struct X11Client {
    transport: Box<dyn Transport>,
    setup: X11Setup,
    screen_index: usize,
    inbuf: Vec<u8>,
    sequence: u16,
    next_resource_id: u64,
    queued_events: VecDeque<X11Event>,
    timeout: Duration,
}

impl X11Client {
    /// Connect to `DISPLAY` explicitly and read authority from the environment.
    pub fn connect(display: &str) -> Result<Self, X11Error> {
        Self::connect_with_config(display, ClientConfig::default())
    }

    pub fn connect_with_config(display: &str, mut config: ClientConfig) -> Result<Self, X11Error> {
        let target = DisplayTarget::parse(display)?;
        config.display_number = target.display;
        config.screen_index = target.screen;
        if config.auth.is_none() && config.read_authority {
            config.auth = load_auth(config.authority_path.as_deref(), target.display)?;
        }
        let transport = target.connect(config.timeout)?;
        Self::from_transport(transport, config)
    }

    /// Perform the setup handshake over an already-open transport.
    pub fn from_transport(
        mut transport: Box<dyn Transport>,
        mut config: ClientConfig,
    ) -> Result<Self, X11Error> {
        transport.set_read_timeout(Some(config.timeout))?;
        transport.set_write_timeout(Some(config.timeout))?;
        if config.auth.is_none() && config.read_authority {
            config.auth = load_auth(config.authority_path.as_deref(), config.display_number)?;
        }
        let request = encode_setup_request(config.auth.as_ref());
        write_all(&mut *transport, &request, config.timeout)?;
        transport.flush()?;

        let deadline = Instant::now() + config.timeout;
        let mut header = [0u8; 8];
        read_exact_until(&mut *transport, &mut header, deadline)?;
        let additional_words = u16::from_le_bytes([header[6], header[7]]) as usize;
        let total = 8usize
            .checked_add(
                additional_words
                    .checked_mul(4)
                    .ok_or_else(|| X11Error::InvalidProtocol("setup length overflow".into()))?,
            )
            .ok_or_else(|| X11Error::InvalidProtocol("setup length overflow".into()))?;
        if total > 16 * 1024 * 1024 {
            return Err(X11Error::InvalidProtocol(format!(
                "setup reply too large: {total} bytes"
            )));
        }
        let mut packet = vec![0u8; total];
        packet[..8].copy_from_slice(&header);
        if total > 8 {
            read_exact_until(&mut *transport, &mut packet[8..], deadline)?;
        }
        let setup = parse_setup_reply(&packet)?;
        if setup.protocol_major != 11 {
            return Err(X11Error::InvalidProtocol(format!(
                "unsupported X11 protocol version {}.{}",
                setup.protocol_major, setup.protocol_minor
            )));
        }
        if config.screen_index >= setup.screens.len() {
            return Err(X11Error::NoScreen(config.screen_index));
        }
        let screen_index = config.screen_index;
        Ok(Self {
            transport,
            setup,
            screen_index,
            inbuf: Vec::new(),
            sequence: 0,
            next_resource_id: 0,
            queued_events: VecDeque::new(),
            timeout: config.timeout,
        })
    }

    pub fn setup(&self) -> &X11Setup {
        &self.setup
    }

    pub fn screen(&self) -> &X11Screen {
        &self.setup.screens[self.screen_index]
    }

    pub fn root_window(&self) -> Window {
        self.screen().root
    }

    pub fn screen_index(&self) -> usize {
        self.screen_index
    }

    pub fn sequence(&self) -> u16 {
        self.sequence
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    pub fn queued_events(&self) -> &VecDeque<X11Event> {
        &self.queued_events
    }

    pub fn take_queued_events(&mut self) -> Vec<X11Event> {
        self.queued_events.drain(..).collect()
    }

    /// Allocate a fresh resource id from the server's base/mask.
    pub fn allocate_id(&mut self) -> Result<u32, X11Error> {
        let mask = self.setup.resource_id_mask;
        let limit = mask as u64 + 1;
        if self.next_resource_id >= limit {
            return Err(X11Error::ResourceExhausted);
        }
        let low = (self.next_resource_id as u32) & mask;
        self.next_resource_id += 1;
        let id = self.setup.resource_id_base | low;
        if id == 0 {
            return self.allocate_id();
        }
        Ok(id)
    }

    fn next_sequence(&mut self) -> u16 {
        self.sequence = self.sequence.wrapping_add(1);
        self.sequence
    }

    fn send_request(&mut self, request: &[u8]) -> Result<u16, X11Error> {
        let max = self.setup.max_request_bytes();
        if max > 0 && request.len() > max {
            return Err(X11Error::InvalidProtocol(format!(
                "request is {} bytes, server maximum is {max}",
                request.len()
            )));
        }
        let sequence = self.next_sequence();
        match write_all(&mut *self.transport, request, self.timeout) {
            Ok(()) => {}
            Err(X11Error::Io(err))
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::BrokenPipe
                        | std::io::ErrorKind::UnexpectedEof
                        | std::io::ErrorKind::ConnectionReset
                ) =>
            {
                return Err(X11Error::ConnectionClosed);
            }
            Err(err) => return Err(err),
        }
        self.transport.flush()?;
        Ok(sequence)
    }

    fn read_packet_until(&mut self, deadline: Instant) -> Result<Option<X11Packet>, X11Error> {
        loop {
            if self.inbuf.len() >= 4 {
                let needs_prefix = self.inbuf[0] == REPLY_PACKET || self.inbuf[0] == 35;
                if !needs_prefix || self.inbuf.len() >= 8 {
                    let total = packet_total_length(&self.inbuf)?;
                    if self.inbuf.len() >= total {
                        let packet: Vec<u8> = self.inbuf.drain(..total).collect();
                        return decode_packet(&packet).map(Some);
                    }
                }
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(None);
            }
            let remaining = deadline.saturating_duration_since(now);
            self.transport.set_read_timeout(Some(remaining))?;
            let mut temp = [0u8; 4096];
            match self.transport.read(&mut temp) {
                Ok(0) => {
                    return Err(X11Error::ConnectionClosed);
                }
                Ok(n) => self.inbuf.extend_from_slice(&temp[..n]),
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err)
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    if Instant::now() >= deadline {
                        return Ok(None);
                    }
                }
                Err(err)
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::UnexpectedEof
                            | std::io::ErrorKind::ConnectionReset
                            | std::io::ErrorKind::BrokenPipe
                    ) =>
                {
                    return Err(X11Error::ConnectionClosed);
                }
                Err(err) => return Err(X11Error::Io(err)),
            }
        }
    }

    fn roundtrip(&mut self, request: &[u8]) -> Result<Vec<u8>, X11Error> {
        let expected = self.send_request(request)?;
        let deadline = Instant::now() + self.timeout;
        loop {
            let Some(packet) = self.read_packet_until(deadline)? else {
                return Err(X11Error::Timeout);
            };
            match packet {
                X11Packet::Reply { sequence, data } => {
                    if sequence != expected {
                        return Err(X11Error::UnexpectedReply {
                            expected,
                            got: sequence,
                        });
                    }
                    return Ok(data);
                }
                X11Packet::Error { error, .. } => return Err(X11Error::ServerError(error)),
                X11Packet::Event { event, .. } => self.queued_events.push_back(event),
            }
        }
    }

    /// Read the next event, queueing responses? Replies read with no pending
    /// request are skipped until an event arrives or `timeout` expires.
    pub fn poll_event(&mut self, timeout: Duration) -> Result<Option<X11Event>, X11Error> {
        if let Some(event) = self.queued_events.pop_front() {
            return Ok(Some(event));
        }
        let deadline = Instant::now() + timeout;
        loop {
            let Some(packet) = self.read_packet_until(deadline)? else {
                return Ok(None);
            };
            match packet {
                X11Packet::Event { event, .. } => return Ok(Some(event)),
                X11Packet::Error { error, .. } => return Err(X11Error::ServerError(error)),
                X11Packet::Reply { .. } => continue,
            }
        }
    }

    pub fn wait_for_event(&mut self, timeout: Duration) -> Result<Option<X11Event>, X11Error> {
        self.poll_event(timeout)
    }

    pub fn flush(&mut self) -> Result<(), X11Error> {
        self.transport.flush()?;
        Ok(())
    }

    pub fn close(&mut self) {
        let _ = self.transport.shutdown();
    }

    // -----------------------------------------------------------------------
    // Core requests
    // -----------------------------------------------------------------------

    pub fn create_window(&mut self, request: &CreateWindow) -> Result<u16, X11Error> {
        let bytes = request.encode()?;
        self.send_request(&bytes)
    }

    /// Allocate an id and send CreateWindow.
    #[allow(clippy::too_many_arguments)]
    pub fn create_window_alloc(
        &mut self,
        parent: Window,
        depth: u8,
        class: WindowClass,
        visual: VisualId,
        x: i16,
        y: i16,
        width: u16,
        height: u16,
        value_mask: u32,
        values: &[u32],
    ) -> Result<Window, X11Error> {
        let window = self.allocate_id()?;
        let request = CreateWindow {
            parent,
            window,
            depth,
            x,
            y,
            width,
            height,
            border_width: 0,
            class: class.as_u16(),
            visual,
            value_mask,
            values: values.to_vec(),
        };
        self.create_window(&request)?;
        Ok(window)
    }

    pub fn change_window_attributes(
        &mut self,
        request: &ChangeWindowAttributes,
    ) -> Result<u16, X11Error> {
        let bytes = request.encode()?;
        self.send_request(&bytes)
    }

    pub fn select_input(&mut self, window: Window, event_mask: u32) -> Result<u16, X11Error> {
        let request = ChangeWindowAttributes {
            window,
            value_mask: CW_EVENT_MASK,
            values: vec![event_mask],
        };
        self.change_window_attributes(&request)
    }

    pub fn map_window(&mut self, window: Window) -> Result<u16, X11Error> {
        let request = SimpleRequest {
            opcode: OP_MAP_WINDOW,
            window,
        }
        .encode()?;
        self.send_request(&request)
    }

    pub fn unmap_window(&mut self, window: Window) -> Result<u16, X11Error> {
        let request = SimpleRequest {
            opcode: OP_UNMAP_WINDOW,
            window,
        }
        .encode()?;
        self.send_request(&request)
    }

    pub fn destroy_window(&mut self, window: Window) -> Result<u16, X11Error> {
        let request = SimpleRequest {
            opcode: OP_DESTROY_WINDOW,
            window,
        }
        .encode()?;
        self.send_request(&request)
    }

    pub fn configure_window(&mut self, request: &ConfigureWindow) -> Result<u16, X11Error> {
        let bytes = request.encode()?;
        self.send_request(&bytes)
    }

    pub fn get_geometry(&mut self, drawable: Drawable) -> Result<GeometryReply, X11Error> {
        let bytes = GetGeometry { drawable }.encode()?;
        let reply = self.roundtrip(&bytes)?;
        parse_geometry_reply(&reply)
    }

    pub fn intern_atom(&mut self, name: &str, only_if_exists: bool) -> Result<Atom, X11Error> {
        let bytes = InternAtom {
            name: name.to_string(),
            only_if_exists,
        }
        .encode()?;
        let reply = self.roundtrip(&bytes)?;
        Ok(parse_intern_atom_reply(&reply)?.atom)
    }

    pub fn get_atom_name(&mut self, atom: Atom) -> Result<String, X11Error> {
        let bytes = GetAtomName { atom }.encode()?;
        let reply = self.roundtrip(&bytes)?;
        Ok(parse_get_atom_name_reply(&reply)?.name)
    }

    pub fn change_property(&mut self, request: &ChangeProperty) -> Result<u16, X11Error> {
        let bytes = request.encode()?;
        self.send_request(&bytes)
    }

    pub fn get_property(&mut self, request: &GetProperty) -> Result<PropertyReply, X11Error> {
        let bytes = request.encode()?;
        let reply = self.roundtrip(&bytes)?;
        parse_get_property_reply(&reply)
    }

    pub fn send_event(&mut self, request: &SendEvent) -> Result<u16, X11Error> {
        let bytes = request.encode()?;
        self.send_request(&bytes)
    }

    pub fn set_selection_owner(&mut self, request: &SetSelectionOwner) -> Result<u16, X11Error> {
        let bytes = request.encode()?;
        self.send_request(&bytes)
    }

    pub fn get_selection_owner(&mut self, selection: Atom) -> Result<Window, X11Error> {
        let bytes = GetSelectionOwner { selection }.encode()?;
        let reply = self.roundtrip(&bytes)?;
        if reply.len() < 12 {
            return Err(X11Error::InvalidProtocol(
                "selection reply too short".into(),
            ));
        }
        Ok(u32::from_le_bytes([
            reply[8], reply[9], reply[10], reply[11],
        ]))
    }

    pub fn convert_selection(&mut self, request: &ConvertSelection) -> Result<u16, X11Error> {
        let bytes = request.encode()?;
        self.send_request(&bytes)
    }

    // -----------------------------------------------------------------------
    // Extension requests (QueryExtension, RandR, XInput2)
    // -----------------------------------------------------------------------

    /// Query whether a named extension is present and where its opcodes live.
    pub fn query_extension(&mut self, name: &str) -> Result<ExtensionInfo, X11Error> {
        let request = encode_query_extension(name)?;
        let reply = self.roundtrip(&request)?;
        parse_extension_reply(&reply)
    }

    pub fn randr_query_version(
        &mut self,
        opcode: u8,
        major: u32,
        minor: u32,
    ) -> Result<RandrVersion, X11Error> {
        let request = encode_randr_query_version(opcode, major, minor)?;
        let reply = self.roundtrip(&request)?;
        parse_randr_query_version_reply(&reply)
    }

    pub fn randr_get_screen_resources(
        &mut self,
        opcode: u8,
        window: Window,
        current: bool,
    ) -> Result<RandrScreenResources, X11Error> {
        let request = encode_randr_get_screen_resources(opcode, window, current)?;
        let reply = self.roundtrip(&request)?;
        parse_randr_screen_resources_reply(&reply)
    }

    pub fn randr_get_output_info(
        &mut self,
        opcode: u8,
        output: u32,
        config_timestamp: u32,
    ) -> Result<RandrOutputInfo, X11Error> {
        let request = encode_randr_get_output_info(opcode, output, config_timestamp)?;
        let reply = self.roundtrip(&request)?;
        parse_randr_output_info_reply(&reply)
    }

    pub fn randr_get_crtc_info(
        &mut self,
        opcode: u8,
        crtc: u32,
        config_timestamp: u32,
    ) -> Result<RandrCrtcInfo, X11Error> {
        let request = encode_randr_get_crtc_info(opcode, crtc, config_timestamp)?;
        let reply = self.roundtrip(&request)?;
        parse_randr_crtc_info_reply(&reply, crtc)
    }

    pub fn randr_select_input(
        &mut self,
        opcode: u8,
        window: Window,
        enable: u32,
    ) -> Result<u16, X11Error> {
        let request = encode_randr_select_input(opcode, window, enable)?;
        self.send_request(&request)
    }

    pub fn xi_query_version(
        &mut self,
        opcode: u8,
        major: u16,
        minor: u16,
    ) -> Result<(u16, u16), X11Error> {
        let request = encode_xi_query_version(opcode, major, minor)?;
        let reply = self.roundtrip(&request)?;
        parse_xi_query_version_reply(&reply)
    }

    pub fn xi_select_events(
        &mut self,
        opcode: u8,
        window: Window,
        masks: &[(u16, u32)],
    ) -> Result<u16, X11Error> {
        let request = encode_xi_select_events(opcode, window, masks)?;
        self.send_request(&request)
    }

    pub fn get_keyboard_mapping(
        &mut self,
        first_keycode: u8,
        count: u8,
    ) -> Result<KeyboardMappingReply, X11Error> {
        let bytes = GetKeyboardMapping::new(first_keycode, count).encode()?;
        let reply = self.roundtrip(&bytes)?;
        parse_keyboard_mapping_reply(&reply, first_keycode, count)
    }

    pub fn get_modifier_mapping(&mut self) -> Result<ModifierMappingReply, X11Error> {
        let bytes = GetModifierMapping.encode()?;
        let reply = self.roundtrip(&bytes)?;
        parse_modifier_mapping_reply(&reply)
    }

    pub fn randr_get_output_primary(
        &mut self,
        opcode: u8,
        window: Window,
    ) -> Result<u32, X11Error> {
        let request = encode_randr_get_output_primary(opcode, window)?;
        let reply = self.roundtrip(&request)?;
        parse_randr_get_output_primary_reply(&reply)
    }

    pub fn randr_set_output_primary(
        &mut self,
        opcode: u8,
        window: Window,
        output: u32,
    ) -> Result<u16, X11Error> {
        let request = encode_randr_set_output_primary(opcode, window, output)?;
        self.send_request(&request)
    }

    pub fn randr_get_output_property(
        &mut self,
        opcode: u8,
        output: u32,
        property: Atom,
        pending: bool,
        delete: bool,
        type_filter: Atom,
        long_offset: u32,
        long_length: u32,
    ) -> Result<RandrOutputProperty, X11Error> {
        let request = encode_randr_get_output_property(
            opcode,
            output,
            property,
            pending,
            delete,
            type_filter,
            long_offset,
            long_length,
        )?;
        let reply = self.roundtrip(&request)?;
        parse_randr_get_output_property_reply(&reply)
    }

    pub fn randr_get_crtc_transform(
        &mut self,
        opcode: u8,
        crtc: u32,
    ) -> Result<RandrCrtcTransform, X11Error> {
        let request = encode_randr_get_crtc_transform(opcode, crtc)?;
        let reply = self.roundtrip(&request)?;
        parse_randr_get_crtc_transform_reply(&reply)
    }

    pub fn get_input_focus(&mut self) -> Result<InputFocusReply, X11Error> {
        let bytes = GetInputFocus.encode()?;
        let reply = self.roundtrip(&bytes)?;
        parse_input_focus_reply(&reply)
    }

    /// Round-trip a no-op request to surface any pending server errors.
    pub fn sync(&mut self) -> Result<(), X11Error> {
        let _ = self.get_input_focus()?;
        Ok(())
    }
}

fn write_all(
    transport: &mut dyn Transport,
    mut data: &[u8],
    timeout: Duration,
) -> Result<(), X11Error> {
    let deadline = Instant::now() + timeout;
    while !data.is_empty() {
        match transport.write(data) {
            Ok(0) => return Err(X11Error::ConnectionClosed),
            Ok(n) => data = &data[n..],
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                if Instant::now() >= deadline {
                    return Err(X11Error::Timeout);
                }
            }
            Err(err) => return Err(X11Error::Io(err)),
        }
    }
    Ok(())
}

fn read_exact_until(
    transport: &mut dyn Transport,
    mut buffer: &mut [u8],
    deadline: Instant,
) -> Result<(), X11Error> {
    while !buffer.is_empty() {
        let now = Instant::now();
        if now >= deadline {
            return Err(X11Error::Timeout);
        }
        let remaining = deadline.saturating_duration_since(now);
        transport.set_read_timeout(Some(remaining))?;
        match transport.read(buffer) {
            Ok(0) => return Err(X11Error::ConnectionClosed),
            Ok(n) => {
                let (_, rest) = buffer.split_at_mut(n);
                buffer = rest;
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                if Instant::now() >= deadline {
                    return Err(X11Error::Timeout);
                }
            }
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::UnexpectedEof
                        | std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::BrokenPipe
                ) =>
            {
                return Err(X11Error::ConnectionClosed);
            }
            Err(err) => return Err(X11Error::Io(err)),
        }
    }
    Ok(())
}
