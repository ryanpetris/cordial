use super::*;
use cordial_core::{
    bluetooth::{DatabaseHash, LAYOUT_REPORTS, LAYOUT_SERVICES},
    gatt::{
        self, Attribute, DATABASE_HASH, GENERIC_ATTRIBUTE, Handles, MAX_ATTRIBUTES, PrimaryService,
        SERVICE_CHANGED, Table, Uuid,
    },
};

const _: () = assert!(LAYOUT_REPORTS <= u32::BITS as usize);

#[derive(Clone, Copy)]
pub(super) enum Step {
    Hash,
    Services,
    ChangeCharacteristic,
    ChangeDescriptor(u16, u16),
    Includes(usize, u16),
    Characteristics(usize),
    Descriptors(usize, usize),
    Reference(usize, usize),
    ServiceChanged,
    ReadFeatures(u16),
    WriteFeatures(u16),
    Map(usize),
    Protocol(usize),
    Subscribe(usize),
    CheckBinding(BindingCheck, BindingStep),
}

#[derive(Clone, Copy)]
pub(super) struct BindingCheck {
    index: u8,
    resume: u8,
    declaration: u16,
    reference: u16,
    expected: [u8; 2],
}

#[derive(Clone, Copy)]
pub(super) enum BindingStep {
    Characteristic,
    Descriptor,
    Reference,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Scope {
    #[default]
    All,
    Information,
    Hid,
}

#[derive(Default)]
pub(super) struct Discovery {
    scope: Scope,
    /// A fault in the rows of the request in flight, with the rank of the service it lies in.
    row_fault: Option<(Error, u8)>,
    last_include: Option<u16>,
    rows: Vec<Attribute>,
    services: Vec<PrimaryService>,
    ranges: Vec<(u16, u16)>,
    references: Vec<(usize, u16, Uuid)>,
    gatt: Option<PrimaryService>,
    change: Option<(u16, u16, u8)>,
    change_cccd: u16,
    pub(super) change_known: bool,
    change_subscription_failed: bool,
    cache_read_invalid: bool,
    check_early_bindings: bool,
    checked_bindings: u32,
    binding_row: Option<bool>,
}

impl Link {
    pub(super) fn input_binding_ready(&self, handle: u16) -> bool {
        !self.setup.check_early_bindings
            || matches!(self.stage, Stage::Ready)
            || self.reports.iter().enumerate().all(|(i, report)| {
                report.value != handle
                    || report.kind == ReportType::Output
                    || self.setup.checked_bindings & (1 << i) != 0
            })
    }

    pub(super) fn use_handles(&mut self, handles: Handles) {
        self.services = handles.services;
        self.reports = handles.reports;
        self.info = information::Information::new(handles.information, handles.batteries);
    }

    fn stop_verifying(&mut self) {
        self.verify = None;
        self.verified_maps = Vec::new();
        self.layout = Layout::default();
    }
}

impl Discovery {
    fn record_binding_row(&mut self, expected: bool) {
        self.binding_row = Some(expected && self.binding_row.is_none());
    }
}

impl Pending {
    pub(super) fn append(&mut self, offset: u16, data: &[u8], limit: usize) -> Result<(), Error> {
        if usize::from(offset) != self.data.len() || self.data.len() + data.len() > limit {
            return Err(Error::InputOverflow);
        }
        self.data
            .try_reserve(data.len())
            .map_err(|_| Error::Capacity)?;
        self.data.extend_from_slice(data);
        Ok(())
    }
}

impl<H: Host> Backend<H> {
    pub(super) fn begin_setup(&mut self, link: &mut Link) -> Result<(), Error> {
        link.stage = Stage::Setup;
        if link.saved && link.layout.hash.is_none() {
            return self.setup(link, Step::Services);
        }
        self.setup(link, Step::Hash)
    }

    pub(super) fn discover(&mut self, link: &mut Link) -> Result<(), Error> {
        self.discover_scope(link, Scope::All)
    }

    fn discover_scope(&mut self, link: &mut Link, scope: Scope) -> Result<(), Error> {
        link.saved = false;
        link.layout = Layout::default();
        link.descriptors = Vec::new();
        link.services = Vec::new();
        link.reports = Vec::new();
        link.info = information::Information::default();
        link.setup = Discovery {
            scope,
            ..Discovery::default()
        };
        self.setup(
            link,
            if scope == Scope::All {
                Step::Hash
            } else {
                Step::Services
            },
        )
    }

    /// Restarts discovery in the widest scope that leaves out services of `rank`.
    fn narrow(&mut self, link: &mut Link, error: Error, rank: u8) -> Result<(), Error> {
        match rank.max(link.setup.scope as u8) {
            0 => self.discover_scope(link, Scope::Information),
            1 => self.discover_scope(link, Scope::Hid),
            _ => Err(error),
        }
    }

    /// The rank of the service a discovery step walks. The service listing itself ranks as
    /// the current scope, so a fault in it narrows by one.
    fn rank(link: &Link, step: Step) -> u8 {
        match step {
            Step::Includes(i, _)
            | Step::Characteristics(i)
            | Step::Descriptors(i, _)
            | Step::Reference(i, _) => gatt::service_rank(link.setup.services[i].uuid),
            _ => link.setup.scope as u8,
        }
    }

    fn setup(&mut self, link: &mut Link, step: Step) -> Result<(), Error> {
        self.submit_setup(link, step, &[])
    }

    fn submit_setup(&mut self, link: &mut Link, step: Step, bytes: &[u8]) -> Result<(), Error> {
        let request = self.sequence()?;
        let token = link.token;
        link.setup.cache_read_invalid = false;
        let result = match step {
            Step::Hash => self.host.read_by_uuid(token, request, DATABASE_HASH),
            Step::Services => self.host.services(token, request),
            Step::ChangeCharacteristic => {
                let gatt = link.setup.gatt.unwrap();
                self.host
                    .characteristics(token, request, gatt.start, gatt.end)
            }
            Step::ChangeDescriptor(start, end) => self.host.descriptors(token, request, start, end),
            Step::Includes(i, start) => {
                link.setup.last_include = None;
                self.host
                    .includes(token, request, start, link.setup.services[i].end)
            }
            Step::Characteristics(i) => {
                let service = link.setup.services[i];
                link.setup.ranges.clear();
                link.setup.references.clear();
                self.host
                    .characteristics(token, request, service.start, service.end)
            }
            Step::Descriptors(_, i) => {
                let (value, end) = link.setup.ranges[i];
                self.host.descriptors(token, request, value + 1, end)
            }
            Step::Reference(_, i) => {
                self.host
                    .read(token, request, link.setup.references[i].1, true)
            }
            Step::ServiceChanged => {
                let (value, _, properties) = link.setup.change.unwrap();
                let cccd = link.setup.change_cccd;
                self.host
                    .subscribe(token, request, value, cccd, properties & 0x20 != 0)
            }
            Step::ReadFeatures(handle) => self.host.read(token, request, handle, false),
            Step::WriteFeatures(handle) => self.host.write(token, request, handle, bytes, true),
            Step::Map(i) => self
                .host
                .read(token, request, link.services[i].report_map, false),
            Step::Protocol(i) => {
                let mode = link.services[i].protocol_mode.unwrap();
                self.host.write(
                    token,
                    request,
                    mode.value,
                    &[1],
                    mode.properties & 0x04 == 0,
                )
            }
            Step::Subscribe(i) => {
                let report = link.reports[i];
                self.host
                    .subscribe(
                        token,
                        request,
                        report.value,
                        report.cccd,
                        report.properties & 0x10 == 0,
                    )
                    .map_err(|_| Error::ConnectionFailed)
            }
            Step::CheckBinding(check, phase) => {
                link.setup.binding_row = None;
                let report = link.reports[usize::from(check.index)];
                match phase {
                    // Include the descriptor handle so an intervening declaration conflicts.
                    BindingStep::Characteristic => self.host.characteristics(
                        token,
                        request,
                        check.declaration,
                        check.reference,
                    ),
                    BindingStep::Descriptor => {
                        self.host
                            .descriptors(token, request, report.value + 1, check.reference)
                    }
                    BindingStep::Reference => self.host.read(token, request, check.reference, true),
                }
            }
        };
        result?;
        link.pending = Some(Pending {
            request,
            operation: Operation::Setup(step),
            data: Vec::new(),
        });
        Ok(())
    }

    pub(super) fn setup_event(
        &mut self,
        link: &mut Link,
        step: Step,
        event: NativeEvent,
    ) -> Result<(), Error> {
        match event {
            NativeEvent::Complete {
                result, att_error, ..
            } => {
                let mut data = link.pending.take().unwrap().data;
                if link.setup.cache_read_invalid {
                    data.clear();
                }
                if let Some((error, rank)) = link.setup.row_fault.take() {
                    if let Err(error) = result
                        && !att_error
                    {
                        return Err(error);
                    }
                    return self.narrow(link, error, rank);
                }
                self.setup_complete(link, step, result, att_error, data)
            }
            _ if link.setup.row_fault.is_some() => Ok(()),
            NativeEvent::Characteristic {
                declaration,
                value,
                properties,
                uuid,
                ..
            } if matches!(step, Step::ChangeCharacteristic) => {
                if let Some((first, end, _)) = link.setup.change.as_mut() {
                    if declaration > *first {
                        *end = (*end).min(declaration - 1);
                    }
                } else {
                    let gatt = link.setup.gatt.unwrap();
                    if uuid.as_u16() == Some(SERVICE_CHANGED)
                        && gatt.start < declaration
                        && declaration < value
                        && value <= gatt.end
                    {
                        link.setup.change = Some((value, gatt.end, properties));
                    }
                }
                Ok(())
            }
            NativeEvent::Descriptor { handle, uuid, .. }
                if matches!(step, Step::ChangeDescriptor(start, end)
                    if (start..=end).contains(&handle)) =>
            {
                if uuid.as_u16() == Some(0x2902) && link.setup.change_cccd == 0 {
                    link.setup.change_cccd = handle;
                }
                Ok(())
            }
            NativeEvent::Descriptor { .. } if matches!(step, Step::ChangeDescriptor(..)) => Ok(()),
            NativeEvent::Characteristic {
                declaration,
                value,
                properties,
                uuid,
                ..
            } if let Step::CheckBinding(check, BindingStep::Characteristic) = step => {
                let report = link.reports[usize::from(check.index)];
                link.setup.record_binding_row(
                    declaration == check.declaration
                        && value == report.value
                        && properties == report.properties
                        && uuid.as_u16() == Some(0x2a4d),
                );
                Ok(())
            }
            NativeEvent::Descriptor { handle, uuid, .. }
                if let Step::CheckBinding(check, BindingStep::Descriptor) = step =>
            {
                let value = link.reports[usize::from(check.index)].value;
                let is_reference = uuid.as_u16() == Some(0x2908);
                if is_reference || handle <= value || handle >= check.reference {
                    link.setup
                        .record_binding_row(handle == check.reference && is_reference);
                }
                Ok(())
            }
            NativeEvent::Data { offset, data, .. }
                if matches!(
                    step,
                    Step::Hash
                        | Step::ReadFeatures(_)
                        | Step::CheckBinding(_, BindingStep::Reference)
                ) =>
            {
                let limit = if matches!(step, Step::CheckBinding(..)) {
                    2
                } else {
                    512
                };
                link.setup.cache_read_invalid |= link
                    .pending
                    .as_mut()
                    .unwrap()
                    .append(offset, data.bytes(), limit)
                    .is_err();
                Ok(())
            }
            NativeEvent::Data { offset, data, .. }
                if matches!(step, Step::Reference(_, _) | Step::Map(_)) =>
            {
                link.pending
                    .as_mut()
                    .unwrap()
                    .append(offset, data.bytes(), hid::DESCRIPTOR_BYTES)
            }
            NativeEvent::Service { .. }
            | NativeEvent::Include { .. }
            | NativeEvent::Characteristic { .. }
            | NativeEvent::Descriptor { .. } => {
                if let Err(error) = Self::setup_row(link, step, event) {
                    // A full table says nothing about the service that filled it.
                    let rank = if error == Error::Capacity {
                        link.setup.scope as u8
                    } else {
                        Self::rank(link, step)
                    };
                    if link.saved || rank == Scope::Hid as u8 {
                        return Err(error);
                    }
                    // Wait for the host to finish the listing before starting a narrower one.
                    link.setup.row_fault = Some((error, rank));
                }
                Ok(())
            }
            _ => Err(Error::UnsupportedHid),
        }
    }

    fn setup_row(link: &mut Link, step: Step, event: NativeEvent) -> Result<(), Error> {
        let discovery = &mut link.setup;
        match (step, event) {
            (
                Step::Services,
                NativeEvent::Service {
                    start, end, uuid, ..
                },
            ) => {
                if uuid.as_u16() == Some(GENERIC_ATTRIBUTE) && start != 0 && start < end {
                    discovery
                        .gatt
                        .get_or_insert(PrimaryService { start, end, uuid });
                }
                if !link.saved {
                    if gatt::service_rank(uuid) < discovery.scope as u8 {
                        return Ok(());
                    }
                    push(
                        &mut discovery.rows,
                        Attribute::primary_service(start, end, uuid)?,
                        MAX_ATTRIBUTES,
                    )?;
                }
                // A saved table cannot match a listing with more than MAX_ATTRIBUTES services.
                let limit = MAX_ATTRIBUTES + usize::from(link.saved);
                if discovery.services.len() < limit {
                    push(
                        &mut discovery.services,
                        PrimaryService { start, end, uuid },
                        limit,
                    )?;
                }
            }
            (
                Step::Includes(i, page_start),
                NativeEvent::Include {
                    handle,
                    start,
                    end,
                    uuid,
                    ..
                },
            ) => {
                let service = discovery.services[i];
                if !(page_start..=service.end).contains(&handle)
                    || discovery.last_include.is_some_and(|last| handle <= last)
                {
                    return Err(Error::UnsupportedHid);
                }
                push(
                    &mut discovery.rows,
                    Attribute::included_service(handle, start, end, uuid)?,
                    MAX_ATTRIBUTES,
                )?;
                discovery.last_include = Some(handle);
            }
            (
                Step::Characteristics(i),
                NativeEvent::Characteristic {
                    declaration,
                    value,
                    properties,
                    uuid,
                    ..
                },
            ) => {
                let service = discovery.services[i];
                if declaration <= service.start || value <= declaration || value > service.end {
                    return Err(Error::UnsupportedHid);
                }
                if let Some((last, end)) = discovery.ranges.last_mut() {
                    if *last >= declaration {
                        return Err(Error::UnsupportedHid);
                    }
                    *end = declaration - 1;
                }
                push(
                    &mut discovery.rows,
                    Attribute::characteristic(declaration, properties, value, uuid)?,
                    MAX_ATTRIBUTES,
                )?;
                if service.uuid.as_u16() == Some(GENERIC_ATTRIBUTE)
                    && uuid.as_u16() == Some(SERVICE_CHANGED)
                {
                    discovery
                        .change
                        .get_or_insert((value, service.end, properties));
                }
                push(&mut discovery.ranges, (value, service.end), MAX_ATTRIBUTES)?;
            }
            (Step::Descriptors(_, i), NativeEvent::Descriptor { handle, uuid, .. }) => {
                let (value, end) = discovery.ranges[i];
                if handle <= value || handle > end {
                    return Err(Error::UnsupportedHid);
                }
                let index = discovery.rows.len();
                push(
                    &mut discovery.rows,
                    Attribute::descriptor(handle, uuid, &[])?,
                    MAX_ATTRIBUTES,
                )?;
                if uuid.as_u16() == Some(0x2908) {
                    push(
                        &mut discovery.references,
                        (index, handle, uuid),
                        MAX_ATTRIBUTES,
                    )?;
                }
            }
            _ => return Err(Error::UnsupportedHid),
        }
        Ok(())
    }

    fn setup_complete(
        &mut self,
        link: &mut Link,
        step: Step,
        result: Result<(), Error>,
        att_error: bool,
        data: Vec<u8>,
    ) -> Result<(), Error> {
        match step {
            Step::ServiceChanged => {
                if !att_error {
                    result?;
                }
                return self.change_subscription(link, result.is_ok());
            }
            Step::ReadFeatures(handle) => {
                if result.is_ok() && !link.setup.cache_read_invalid {
                    let mut data = data;
                    let default = [1];
                    let bytes: &[u8] = match data.first_mut() {
                        Some(features) if *features & 1 == 0 => {
                            *features |= 1;
                            &data
                        }
                        None => &default[..],
                        _ => return self.hid_setup(link),
                    };
                    if self
                        .submit_setup(link, Step::WriteFeatures(handle), bytes)
                        .is_ok()
                    {
                        return Ok(());
                    }
                }
                return self.hid_setup(link);
            }
            Step::WriteFeatures(_) => return self.hid_setup(link),
            Step::CheckBinding(check, phase) => {
                if !att_error {
                    result?;
                }
                return self.complete_binding_check(link, check, phase, result.is_ok(), &data);
            }
            _ => {}
        }
        if let Err(error) = result {
            match step {
                // The device has no hash, keeps the value to itself, or lists no includes.
                Step::Hash | Step::Reference(_, _) | Step::Includes(_, _) if att_error => {}
                Step::ChangeCharacteristic | Step::ChangeDescriptor(..) if att_error => {}
                Step::Services | Step::Subscribe(_) if link.saved && att_error => {
                    self.invalidate(link);
                    return Ok(());
                }
                Step::Characteristics(_) | Step::Descriptors(_, _) if att_error => {
                    return self.narrow(link, error, Self::rank(link, step));
                }
                Step::Subscribe(_) => return Err(Error::ConnectionFailed),
                _ => return Err(error),
            }
        }
        match step {
            Step::Hash => {
                let hash = if result.is_ok() {
                    <[u8; 16]>::try_from(data.as_slice()).ok().map(DatabaseHash)
                } else {
                    None
                };
                if link.saved {
                    if hash == link.layout.hash {
                        link.stage = Stage::InputReady;
                        return self.cache_setup(link);
                    }
                    self.invalidate(link);
                    return Ok(());
                }
                link.layout.hash = hash;
                self.setup(link, Step::Services)
            }
            Step::Services if link.saved => {
                if link
                    .layout
                    .table
                    .as_ref()
                    .unwrap()
                    .primary_services()
                    .eq(link.setup.services.iter().copied())
                {
                    link.setup.check_early_bindings = true;
                    self.cache_setup(link)
                } else {
                    self.invalidate(link);
                    Ok(())
                }
            }
            Step::Services => {
                if !link
                    .setup
                    .services
                    .iter()
                    .any(|s| gatt::service_rank(s.uuid) == Scope::Hid as u8)
                {
                    return Err(Error::UnsupportedHid);
                }
                if link.setup.gatt.is_none() {
                    self.watch_discovered_change(link, None);
                } else if link.setup.scope != Scope::All {
                    return self.setup(link, Step::ChangeCharacteristic);
                }
                self.include_from(link, 0)
            }
            Step::ChangeCharacteristic => {
                if result.is_ok() {
                    if self.watch_discovered_change(link, link.setup.change.map(|c| c.0)) {
                        return Ok(());
                    }
                    if let Some((value, end, properties)) = link.setup.change
                        && value < end
                        && properties & 0x30 != 0
                    {
                        return self.setup(link, Step::ChangeDescriptor(value + 1, end));
                    }
                } else {
                    link.setup.change = None;
                }
                self.include_from(link, 0)
            }
            Step::ChangeDescriptor(..) => {
                if result.is_err() {
                    link.setup.change_cccd = 0;
                }
                self.include_from(link, 0)
            }
            Step::Includes(i, _) => {
                if result.is_ok()
                    && let Some(last) = link.setup.last_include
                    && last < link.setup.services[i].end
                {
                    return self.setup(link, Step::Includes(i, last + 1));
                }
                self.setup(link, Step::Characteristics(i))
            }
            Step::Characteristics(i) => {
                if link.setup.services[i].uuid.as_u16() == Some(GENERIC_ATTRIBUTE)
                    && self.watch_discovered_change(link, link.setup.change.map(|c| c.0))
                {
                    return Ok(());
                }
                self.describe_from(link, i, 0)
            }
            Step::Descriptors(i, j) => self.describe_from(link, i, j + 1),
            Step::Reference(i, j) => {
                let (index, handle, uuid) = link.setup.references[j];
                if result.is_ok() {
                    link.setup.rows[index] = Attribute::descriptor(handle, uuid, &data)?;
                }
                self.reference_from(link, i, j + 1)
            }
            Step::Map(i) => {
                let map = Self::map(data)?;
                push(
                    &mut link.descriptors,
                    Descriptor::from_slice(ServiceId(i as u16), &map.0)?,
                    LAYOUT_SERVICES,
                )?;
                push(&mut link.layout.maps, map, LAYOUT_SERVICES)?;
                if link.services[i].protocol_mode.is_some() {
                    self.setup(link, Step::Protocol(i))
                } else {
                    self.next_map(link, i)
                }
            }
            Step::Protocol(i) => self.next_map(link, i),
            Step::Subscribe(i) => self.check_early_bindings(link, i + 1),
            Step::ServiceChanged
            | Step::ReadFeatures(_)
            | Step::WriteFeatures(_)
            | Step::CheckBinding(..) => unreachable!(),
        }
    }

    fn check_early_bindings(&mut self, link: &mut Link, resume: usize) -> Result<(), Error> {
        if link.setup.check_early_bindings
            && !link.early.is_empty()
            && let Some((index, report)) = link.early.iter().find_map(|(handle, _)| {
                link.reports.iter().copied().enumerate().find(|(i, r)| {
                    r.value == *handle
                        && r.kind != ReportType::Output
                        && link.setup.checked_bindings & (1 << i) == 0
                })
            })
        {
            let Some((declaration, reference, expected)) = link
                .layout
                .table
                .as_ref()
                .and_then(|table| table.report_binding(report))
            else {
                self.invalidate(link);
                return Ok(());
            };
            let check = BindingCheck {
                index: index as u8,
                resume: resume as u8,
                declaration,
                reference,
                expected,
            };
            return self.setup(link, Step::CheckBinding(check, BindingStep::Characteristic));
        }
        self.subscribe_from(link, resume)
    }

    fn complete_binding_check(
        &mut self,
        link: &mut Link,
        check: BindingCheck,
        phase: BindingStep,
        success: bool,
        data: &[u8],
    ) -> Result<(), Error> {
        let matches = match phase {
            BindingStep::Characteristic | BindingStep::Descriptor => {
                link.setup.binding_row == Some(true)
            }
            BindingStep::Reference => data == check.expected,
        };
        if !success || !matches {
            self.invalidate(link);
            return Ok(());
        }
        let next = match phase {
            BindingStep::Characteristic => BindingStep::Descriptor,
            BindingStep::Descriptor => BindingStep::Reference,
            BindingStep::Reference => {
                link.setup.checked_bindings |= 1 << check.index;
                self.flush(link)?;
                return self.check_early_bindings(link, usize::from(check.resume));
            }
        };
        self.setup(link, Step::CheckBinding(check, next))
    }

    fn include_from(&mut self, link: &mut Link, service: usize) -> Result<(), Error> {
        self.setup(
            link,
            Step::Includes(service, link.setup.services[service].start),
        )
    }

    fn describe_from(
        &mut self,
        link: &mut Link,
        service: usize,
        start: usize,
    ) -> Result<(), Error> {
        if let Some(i) = (start..link.setup.ranges.len()).find(|&i| {
            let (value, end) = link.setup.ranges[i];
            value < end
        }) {
            self.setup(link, Step::Descriptors(service, i))
        } else {
            self.reference_from(link, service, 0)
        }
    }

    fn reference_from(
        &mut self,
        link: &mut Link,
        service: usize,
        index: usize,
    ) -> Result<(), Error> {
        if index < link.setup.references.len() {
            return self.setup(link, Step::Reference(service, index));
        }
        if service + 1 < link.setup.services.len() {
            return self.include_from(link, service + 1);
        }
        let discovery = core::mem::take(&mut link.setup);
        link.setup.scope = discovery.scope;
        link.setup.change = discovery.change;
        link.setup.change_cccd = discovery.change_cccd;
        let table = Table::new(discovery.rows).and_then(|table| Ok((table.interpret()?, table)));
        match table {
            Ok((handles, table)) => {
                link.use_handles(handles);
                link.layout.table = Some(table);
                self.cache_setup(link)
            }
            Err(error) => {
                let rank = link.setup.scope as u8;
                self.narrow(link, error, rank)
            }
        }
    }

    fn cache_setup(&mut self, link: &mut Link) -> Result<(), Error> {
        if let Some((value, cccd, properties)) =
            link.layout.table.as_ref().and_then(Table::service_changed)
        {
            link.setup.change = Some((value, value, properties));
            link.setup.change_cccd = cccd;
        }
        if let Some((_, _, properties)) = link.setup.change {
            if link.setup.change_cccd != 0 && properties & 0x30 != 0 {
                return self.setup(link, Step::ServiceChanged);
            }
            return self.change_subscription(link, false);
        }
        self.cache_features(link)
    }

    fn watch_discovered_change(&mut self, link: &mut Link, handle: Option<u16>) -> bool {
        link.setup.change_known = true;
        link.change_handle = handle;
        self.host.watch_change(link.token, handle);
        let changed =
            handle.is_some_and(|h| link.early_change_lost || link.early_changes.contains(&h));
        link.early_changes.clear();
        link.early_change_lost = false;
        if changed {
            self.invalidate(link);
        }
        changed
    }

    fn change_subscription(&mut self, link: &mut Link, subscribed: bool) -> Result<(), Error> {
        if subscribed {
            link.setup.check_early_bindings = false;
        } else {
            // Without a working change channel, a matching service list does not validate handles.
            if link.saved && link.layout.hash.is_none() {
                self.invalidate(link);
                return Ok(());
            }
            link.setup.change_subscription_failed = link.layout.hash.is_none();
        }
        self.cache_features(link)
    }

    fn cache_features(&mut self, link: &mut Link) -> Result<(), Error> {
        if link.saved {
            link.stage = Stage::InputReady;
        }
        if !link.features_checked
            && link.layout.hash.is_some()
            && let Some(handle) = link
                .layout
                .table
                .as_ref()
                .and_then(Table::client_supported_features)
        {
            link.features_checked = true;
            if self.setup(link, Step::ReadFeatures(handle)).is_ok() {
                return Ok(());
            }
        }
        self.hid_setup(link)
    }

    fn hid_setup(&mut self, link: &mut Link) -> Result<(), Error> {
        if link.saved {
            self.check_early_bindings(link, 0)
        } else {
            self.setup(link, Step::Map(0))
        }
    }

    fn map(mut data: Vec<u8>) -> Result<ReportMap, Error> {
        if data.is_empty() {
            return Err(Error::UnsupportedHid);
        }
        data.shrink_to_fit();
        Ok(ReportMap(data))
    }

    fn next_map(&mut self, link: &mut Link, index: usize) -> Result<(), Error> {
        if index + 1 < link.services.len() {
            self.setup(link, Step::Map(index + 1))
        } else {
            link.stage = Stage::InputReady;
            self.subscribe_from(link, 0)
        }
    }

    pub(super) fn publish_input(&mut self, link: &mut Link, layout: Option<Layout>) {
        link.invalidated = false;
        let descriptors = core::mem::take(&mut link.descriptors);
        let event = if matches!(link.stage, Stage::Ready) {
            Event::Connected {
                link: link.id,
                descriptors,
                max_output: link.max_output,
                layout,
            }
        } else {
            Event::InputReady {
                link: link.id,
                descriptors,
                max_output: link.max_output,
            }
        };
        self.events.push_back(event);
    }

    fn subscribe_from(&mut self, link: &mut Link, start: usize) -> Result<(), Error> {
        if let Some(i) = (start..link.reports.len()).find(|&i| {
            let report = link.reports[i];
            gatt::report_notifying(report.kind, report.properties)
        }) {
            return self.setup(link, Step::Subscribe(i));
        }

        link.stage = Stage::Ready;
        link.early_changes = Vec::new();
        link.early_change_lost = false;
        let discovery = core::mem::take(&mut link.setup);
        link.existing_bonds = Vec::new();
        let layout = if link.saved {
            link.verify = Some(0);
            None
        } else {
            let layout = core::mem::take(&mut link.layout);
            (discovery.scope == Scope::All && !discovery.change_subscription_failed)
                .then_some(layout)
        };
        if !link.descriptors.is_empty() {
            if !link.saved && layout.is_none() && !link.invalidated {
                self.events
                    .push_back(Event::LayoutInvalidated { link: link.id });
            }
            self.publish_input(link, layout);
        } else {
            self.events.push_back(Event::SubscriptionsReady {
                reused: link.saved,
                link: link.id,
                layout,
            });
        }
        self.flush(link)
    }

    pub(super) fn verify_poll(&mut self, link: &mut Link) {
        let Some(index) = link.verify else { return };
        if link.closing || link.pending.is_some() || link.info.busy() || !link.early.is_empty() {
            return;
        }
        if core::mem::take(&mut link.verify_yield) {
            return;
        }
        let submitted = self.sequence().and_then(|request| {
            self.host
                .read(link.token, request, link.services[index].report_map, false)?;
            link.pending = Some(Pending {
                request,
                operation: Operation::Verify(index),
                data: Vec::new(),
            });
            Ok(())
        });
        if submitted.is_err() {
            link.stop_verifying();
        }
    }

    pub(super) fn verify_event(
        &mut self,
        link: &mut Link,
        index: usize,
        event: NativeEvent,
    ) -> Result<(), Error> {
        match event {
            NativeEvent::Data { offset, data, .. } if link.verify.is_some() => {
                if link
                    .pending
                    .as_mut()
                    .unwrap()
                    .append(offset, data.bytes(), hid::DESCRIPTOR_BYTES)
                    .is_err()
                {
                    // Keep the ATT slot until the host completes the read.
                    link.stop_verifying();
                }
            }
            NativeEvent::Complete { result, .. } => {
                let data = link.pending.take().unwrap().data;
                // A refused read does not show that the saved table is wrong.
                if result.is_err() || link.verify.is_none() {
                    link.stop_verifying();
                    return Ok(());
                }
                push(&mut link.verified_maps, ReportMap(data), LAYOUT_SERVICES)?;
                if index + 1 < link.services.len() {
                    link.verify = Some(index + 1);
                    link.verify_yield = true;
                } else if link.verified_maps == link.layout.maps {
                    link.stop_verifying();
                } else {
                    let maps = core::mem::take(&mut link.verified_maps);
                    if maps.iter().any(|m| m.0.is_empty()) {
                        return Err(Error::UnsupportedHid);
                    }
                    let descriptors = compile(&maps)?;
                    let mut layout = core::mem::take(&mut link.layout);
                    layout.maps = maps;
                    link.verify = None;
                    self.events.push_back(Event::Layout {
                        link: link.id,
                        descriptors,
                        layout,
                    });
                }
            }
            NativeEvent::Data { .. } => {}
            _ => return Err(Error::UnsupportedHid),
        }
        Ok(())
    }
}
