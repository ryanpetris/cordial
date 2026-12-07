use cordial_core::{
    bluetooth::{LayoutReport, ReportType},
    gatt::{
        Attribute, HidService, InformationEndpoint, MAX_ATTRIBUTES, PrimaryService, ProtocolMode,
        Table, Uuid, is_battery_value, report_notifying, service_rank,
    },
    model::errors::ErrorCode::{Capacity, UnsupportedHid},
};

fn service(start: u16, end: u16, uuid: impl Into<Uuid>) -> Attribute {
    Attribute::primary_service(start, end, uuid.into()).unwrap()
}

fn characteristic(handle: u16, uuid: impl Into<Uuid>, properties: u8) -> Attribute {
    Attribute::characteristic(handle, properties, handle + 1, uuid.into()).unwrap()
}

fn descriptor(handle: u16, uuid: u16) -> Attribute {
    Attribute::descriptor(handle, uuid.into(), &[]).unwrap()
}

fn reference(handle: u16, bytes: &[u8]) -> Attribute {
    Attribute::descriptor(handle, 0x2908.into(), bytes).unwrap()
}

fn hid(start: u16, end: u16) -> [Attribute; 2] {
    [
        service(start, end, 0x1812),
        characteristic(start + 1, 0x2a4b, 0x02),
    ]
}

fn input(start: u16, id: u8) -> [Attribute; 3] {
    [
        characteristic(start, 0x2a4d, 0x10),
        descriptor(start + 2, 0x2902),
        reference(start + 3, &[id, 1]),
    ]
}

fn keyboard() -> Vec<Attribute> {
    let vendor = Uuid::from_wire(&[
        0x90, 0x81, 0x72, 0x63, 0x54, 0x45, 0x36, 0x27, 0x18, 0x09, 0xba, 0xcb, 0xdc, 0xed, 0xfe,
        0x01,
    ])
    .unwrap();
    [
        service(1, 6, 0x1800),
        characteristic(2, 0x2a00, 0x02),
        characteristic(5, 0x2a01, 0x00),
        service(7, 10, 0x180a),
        characteristic(8, 0x2a50, 0x02),
        descriptor(10, 0x2902),
        service(11, 24, 0x180f),
        characteristic(12, 0x2a19, 0x12),
        descriptor(14, 0x2904),
        descriptor(15, 0x2902),
        descriptor(17, 0x2902),
        descriptor(18, 0x2904),
        characteristic(19, 0x2bed, 0x02),
        descriptor(21, 0x2904),
        characteristic(22, 0x2a04, 0x02),
        descriptor(24, 0x2902),
        service(25, 30, vendor),
        characteristic(26, vendor, 0x12),
        Attribute::descriptor(28, vendor, &[]).unwrap(),
        service(31, 54, 0x1812),
        Attribute::included_service(32, 11, 24, Some(0x180f)).unwrap(),
        characteristic(33, 0x2a4b, 0x02),
        characteristic(35, 0x2a4e, 0x04),
        characteristic(37, 0x2a4d, 0x20),
        descriptor(39, 0x2901),
        reference(40, &[1, 1]),
        descriptor(41, 0x2902),
        characteristic(42, 0x2a4d, 0x08),
        reference(44, &[1, 2]),
        characteristic(45, 0x2a4d, 0x12),
        reference(47, &[1, 3]),
        descriptor(48, 0x2902),
        characteristic(49, vendor, 0x02),
        reference(51, &[]),
    ]
    .into()
}

#[test]
fn interprets_keyboard() {
    let handles = Table::new(keyboard()).unwrap().interpret().unwrap();
    assert_eq!(
        handles.services,
        [HidService {
            report_map: 34,
            protocol_mode: Some(ProtocolMode {
                value: 36,
                properties: 0x04
            }),
        }]
    );
    assert_eq!(
        handles.reports,
        [
            LayoutReport {
                service: 0,
                kind: ReportType::Input,
                id: 1,
                value: 38,
                properties: 0x20,
                cccd: 41
            },
            LayoutReport {
                service: 0,
                kind: ReportType::Output,
                id: 1,
                value: 43,
                properties: 0x08,
                cccd: 0
            },
            LayoutReport {
                service: 0,
                kind: ReportType::Feature,
                id: 1,
                value: 46,
                properties: 0x12,
                cccd: 48
            },
        ]
    );
    assert_eq!(handles.batteries, 1);
    assert_eq!(
        handles.information.as_slice(),
        [
            InformationEndpoint {
                uuid: 0x2a19,
                instance: 0,
                value: 13,
                properties: 0x12,
                cccd: 15
            },
            InformationEndpoint {
                uuid: 0x2904,
                instance: 0,
                value: 14,
                properties: 0x02,
                cccd: 0
            },
            InformationEndpoint {
                uuid: 0x2904,
                instance: 0,
                value: 18,
                properties: 0x02,
                cccd: 0
            },
            InformationEndpoint {
                uuid: 0x2bed,
                instance: 0,
                value: 20,
                properties: 0x02,
                cccd: 0
            },
            InformationEndpoint {
                uuid: 0x2a50,
                instance: 0,
                value: 9,
                properties: 0x02,
                cccd: 0
            },
            InformationEndpoint {
                uuid: 0x2a00,
                instance: 0,
                value: 3,
                properties: 0x02,
                cccd: 0
            },
        ]
    );
}

#[test]
fn assigns_report_service_indexes_in_handle_order() {
    let rows = hid(50, 60)
        .into_iter()
        .chain(input(54, 1))
        .chain(hid(1, 10))
        .chain(input(5, 1))
        .collect();
    let handles = Table::new(rows).unwrap().interpret().unwrap();
    assert_eq!(
        handles.services,
        [
            HidService {
                report_map: 3,
                protocol_mode: None
            },
            HidService {
                report_map: 52,
                protocol_mode: None
            },
        ]
    );
    assert_eq!(
        handles
            .reports
            .iter()
            .map(|r| (r.service, r.id, r.value))
            .collect::<Vec<_>>(),
        [(0, 1, 6), (1, 1, 55)],
    );
}

#[test]
fn sorts_rows_and_round_trips_storage_bytes() {
    let mut rows = keyboard();
    rows.push(Attribute::included_service(52, 25, 30, None).unwrap());
    rows.reverse();
    let table = Table::new(rows).unwrap();
    assert!(
        table
            .rows()
            .windows(2)
            .all(|pair| pair[0].stored_parts().0 < pair[1].stored_parts().0)
    );
    let parts = |handle| {
        table
            .rows()
            .iter()
            .map(Attribute::stored_parts)
            .find(|row| row.0 == handle)
            .unwrap()
    };
    assert_eq!(parts(11), (11, &[0x00, 0x28][..], &[0x0f, 0x18][..], 24));
    assert_eq!(
        parts(32),
        (32, &[0x02, 0x28][..], &[11, 0, 24, 0, 0x0f, 0x18][..], 0)
    );
    assert_eq!(parts(52), (52, &[0x02, 0x28][..], &[25, 0, 30, 0][..], 0));
    assert_eq!(
        parts(33),
        (33, &[0x03, 0x28][..], &[0x02, 34, 0, 0x4b, 0x2a][..], 0)
    );
    assert_eq!(parts(40), (40, &[0x08, 0x29][..], &[1, 1][..], 0));
    assert_eq!(parts(41), (41, &[0x02, 0x29][..], &[][..], 0));
    let vendor = parts(25).2;
    assert_eq!(vendor.len(), 16);
    assert_eq!(parts(26).2, [&[0x12, 27, 0], vendor].concat());
    assert_eq!(parts(28).1, vendor);
    assert_eq!(Uuid::from_wire(vendor).unwrap().as_u16(), None);
    assert_eq!(
        Uuid::from_wire(&[0x12, 0x18]).unwrap().as_u16(),
        Some(0x1812)
    );
    assert_eq!(Uuid::from(0x1812).as_wire(), &[0x12, 0x18]);
    let decoded = table
        .rows()
        .iter()
        .map(|row| {
            let (handle, kind, value, end) = row.stored_parts();
            Attribute::from_stored(handle, kind, value, end).unwrap()
        })
        .collect();
    assert_eq!(Table::new(decoded).unwrap(), table);
}

#[test]
fn validates_row_bounds() {
    for (handle, kind, value, end) in [
        (0, &[0x02, 0x29][..], &[][..], 0),
        (65536, &[0x02, 0x29], &[], 0),
        (1, &[0x00, 0x28], &[0x12, 0x18], 65536),
        (2, &[0x00, 0x28], &[0x12, 0x18], 1),
        (2, &[0x00, 0x28], &[0x12], 2),
        (2, &[0x02, 0x29], &[], 2),
        (2, &[], &[], 0),
        (2, &[1], &[], 0),
        (2, &[1; 15], &[], 0),
        (2, &[1; 17], &[], 0),
        (2, &[0x03, 0x28], &[1; 20], 0),
    ] {
        assert_eq!(
            Attribute::from_stored(handle, kind, value, end),
            Err(UnsupportedHid)
        );
    }
    assert!(Attribute::from_stored(65535, &[0x00, 0x28], &[0x12, 0x18], 65535).is_ok());

    let row = descriptor(5, 0x2902);
    assert_eq!(Table::new(vec![row, row]), Err(UnsupportedHid));
    let mut rows = (1..=MAX_ATTRIBUTES as u16)
        .map(|h| descriptor(h, 0x2902))
        .collect::<Vec<_>>();
    assert_eq!(
        Table::new(rows.clone()).unwrap().rows().len(),
        MAX_ATTRIBUTES
    );
    rows.push(descriptor(MAX_ATTRIBUTES as u16 + 1, 0x2902));
    assert_eq!(Table::new(rows), Err(Capacity));
}

#[test]
fn requires_usable_hid_services() {
    let cases = [
        ("no HID service", vec![service(1, 3, 0x1800)]),
        (
            "overlap outside HID",
            [
                &hid(1, 20)[..],
                &input(4, 1),
                &[service(30, 40, 0x1800), service(40, 45, 0x180f)],
            ]
            .concat(),
        ),
        (
            "missing report map",
            [&[service(1, 20, 0x1812)][..], &input(4, 1)].concat(),
        ),
        (
            "second service missing report map",
            [&hid(1, 20)[..], &input(4, 1), &[service(21, 25, 0x1812)]].concat(),
        ),
        (
            "two report maps",
            [
                &hid(1, 20)[..],
                &input(4, 1),
                &[characteristic(10, 0x2a4b, 0x02)],
            ]
            .concat(),
        ),
        (
            "no input report",
            [
                &hid(1, 20)[..],
                &[characteristic(4, 0x2a4d, 0x08), reference(6, &[1, 2])],
            ]
            .concat(),
        ),
        (
            "crossed value handle",
            [
                &hid(1, 20)[..],
                &[
                    Attribute::characteristic(4, 0x10, 10, 0x2a4d.into()).unwrap(),
                    characteristic(10, 0x2a01, 0x02),
                    descriptor(12, 0x2902),
                    reference(13, &[1, 1]),
                ],
            ]
            .concat(),
        ),
    ];
    for (name, rows) in cases {
        assert_eq!(
            Table::new(rows).unwrap().interpret().unwrap_err(),
            UnsupportedHid,
            "{name}"
        );
    }

    let mut rows = Vec::new();
    for start in [1, 21, 41, 61] {
        rows.extend(hid(start, start + 19));
        rows.extend(input(start + 3, 0));
        let result = Table::new(rows.clone()).unwrap().interpret();
        if start == 61 {
            assert_eq!(result.unwrap_err(), Capacity);
        } else {
            assert_eq!(result.unwrap().services.len(), usize::from(start / 20 + 1));
        }
    }
}

#[test]
fn validates_each_report_and_its_descriptor_range() {
    let cases = [
        ("missing reference", vec![characteristic(9, 0x2a4d, 0x08)]),
        (
            "short reference",
            vec![characteristic(9, 0x2a4d, 0x08), reference(11, &[2])],
        ),
        (
            "long reference",
            vec![characteristic(9, 0x2a4d, 0x08), reference(11, &[2, 2, 0])],
        ),
        (
            "unknown report type",
            vec![characteristic(9, 0x2a4d, 0x08), reference(11, &[2, 4])],
        ),
        (
            "second reference",
            vec![
                characteristic(9, 0x2a4d, 0x08),
                reference(11, &[2, 2]),
                reference(12, &[2, 2]),
            ],
        ),
        (
            "second CCCD",
            vec![
                characteristic(9, 0x2a4d, 0x20),
                descriptor(11, 0x2902),
                reference(12, &[2, 1]),
                descriptor(13, 0x2902),
            ],
        ),
        ("same report tuple", input(9, 1).into()),
        (
            "input without notification or indication",
            vec![
                characteristic(9, 0x2a4d, 0x02),
                reference(11, &[2, 1]),
                descriptor(12, 0x2902),
            ],
        ),
        (
            "input without CCCD",
            vec![characteristic(9, 0x2a4d, 0x20), reference(11, &[2, 1])],
        ),
        (
            "notifying feature without CCCD",
            vec![characteristic(9, 0x2a4d, 0x12), reference(11, &[2, 3])],
        ),
        (
            "CCCD before value handle",
            vec![
                Attribute::characteristic(9, 0x20, 12, 0x2a4d.into()).unwrap(),
                descriptor(11, 0x2902),
                reference(13, &[2, 1]),
            ],
        ),
        (
            "reference belongs to the next characteristic",
            vec![
                characteristic(9, 0x2a4d, 0x20),
                descriptor(11, 0x2902),
                characteristic(12, 0x2a01, 0x02),
                reference(14, &[2, 1]),
            ],
        ),
        (
            "reference past service end",
            vec![characteristic(25, 0x2a4d, 0x08), reference(27, &[2, 2])],
        ),
    ];
    for (name, extra) in cases {
        let rows = [&hid(1, 26)[..], &input(4, 1), &extra].concat();
        assert_eq!(
            Table::new(rows).unwrap().interpret().unwrap_err(),
            UnsupportedHid,
            "{name}"
        );
    }

    let rows = [
        &hid(1, 20)[..],
        &input(4, 1),
        &[characteristic(9, 0x2a4d, 0x02), reference(11, &[2, 3])],
    ]
    .concat();
    let handles = Table::new(rows).unwrap().interpret().unwrap();
    assert_eq!(handles.reports[1].cccd, 0);
}

#[test]
fn limits_reports_not_characteristics() {
    let mut rows = hid(1, 255).to_vec();
    for id in 0..32 {
        rows.extend(input(10 + u16::from(id) * 5, id));
    }
    rows.push(characteristic(172, 0x2a4a, 0x02));
    assert_eq!(
        Table::new(rows.clone())
            .unwrap()
            .interpret()
            .unwrap()
            .reports
            .len(),
        32
    );
    rows.extend(input(180, 32));
    assert_eq!(Table::new(rows).unwrap().interpret().unwrap_err(), Capacity);
}

#[test]
fn limits_information_without_rejecting_hid_or_undercounting_batteries() {
    let mut rows = [&hid(1, 20)[..], &input(4, 1)].concat();
    for i in 0..5 {
        let start = 100 + i * 10;
        rows.extend([
            service(start, start + 9, 0x180f),
            characteristic(
                start + 1,
                [0x2a19, 0x2bed, 0x2bf0, 0x2be9, 0x2a19][usize::from(i)],
                0x02,
            ),
        ]);
    }
    let handles = Table::new(rows.clone()).unwrap().interpret().unwrap();
    assert_eq!(handles.batteries, 4);
    assert_eq!(
        handles
            .information
            .iter()
            .map(|e| (e.uuid, e.instance, e.value))
            .collect::<Vec<_>>(),
        [
            (0x2a19, 0, 102),
            (0x2bed, 1, 112),
            (0x2bf0, 2, 122),
            (0x2be9, 3, 132)
        ],
    );
    rows.extend((103..110).map(|h| descriptor(h, 0x2904)));
    rows.push(service(21, 90, 0x180a));
    for (i, uuid) in (0x2a24..=0x2a29)
        .chain([0x2a50])
        .cycle()
        .take(22)
        .enumerate()
    {
        rows.push(characteristic(22 + i as u16 * 2, uuid, 0x02));
    }
    let handles = Table::new(rows).unwrap().interpret().unwrap();
    assert_eq!(handles.batteries, 4);
    assert_eq!(handles.information.len(), 32);
    assert_eq!(handles.information[7].value, 109);
    assert_eq!(handles.information[10].instance, 3);
    assert_eq!(handles.information[11].value, 23);
    assert_eq!(handles.information[31].value, 63);
}

#[test]
fn ignores_malformed_optional_information() {
    let rows = [
        &hid(1, 20)[..],
        &input(4, 1),
        &[
            service(21, 30, 0x1800),
            Attribute::from_stored(22, &[0x03, 0x28], &[0x02], 0).unwrap(),
            Attribute::characteristic(25, 0x02, 31, 0x2a00.into()).unwrap(),
            characteristic(27, 0x2a01, 0x02),
        ],
    ]
    .concat();
    let handles = Table::new(rows).unwrap().interpret().unwrap();
    assert_eq!(
        handles.information.as_slice(),
        [InformationEndpoint {
            uuid: 0x2a01,
            instance: 0,
            value: 28,
            properties: 0x02,
            cccd: 0
        }],
    );
}

#[test]
fn compares_the_complete_primary_service_listing() {
    let table = Table::new(vec![
        service(7, 11, 0x1812),
        Attribute::included_service(8, 1, 5, Some(0x180f)).unwrap(),
        service(1, 5, 0x180f),
    ])
    .unwrap();
    let battery = PrimaryService {
        start: 1,
        end: 5,
        uuid: 0x180f.into(),
    };
    let hid = PrimaryService {
        start: 7,
        end: 11,
        uuid: 0x1812.into(),
    };
    for (fresh, equal) in [
        (vec![battery, hid], true),
        (vec![battery, PrimaryService { start: 6, ..hid }], false),
        (vec![battery, PrimaryService { end: 12, ..hid }], false),
        (
            vec![
                battery,
                PrimaryService {
                    uuid: 0x180a.into(),
                    ..hid
                },
            ],
            false,
        ),
        (
            vec![
                battery,
                hid,
                PrimaryService {
                    start: 12,
                    end: 15,
                    uuid: 0x180a.into(),
                },
            ],
            false,
        ),
        (vec![hid], false),
        (vec![hid, battery], false),
    ] {
        assert_eq!(table.primary_services().eq(fresh), equal);
    }
}

#[test]
fn classifies_battery_values_and_notifying_reports() {
    for (uuid, battery_value) in [
        (0x2a19, true),
        (0x2bed, true),
        (0x2bf0, true),
        (0x2be9, true),
        (0x180f, false),
        (0x2904, false),
        (0x2a00, false),
    ] {
        assert_eq!(is_battery_value(uuid), battery_value);
    }
    for (kind, properties, notifying) in [
        (ReportType::Input, 0, true),
        (ReportType::Output, 0x30, false),
        (ReportType::Feature, 0x02, false),
        (ReportType::Feature, 0x10, true),
        (ReportType::Feature, 0x20, true),
    ] {
        assert_eq!(report_notifying(kind, properties), notifying);
    }
}

/// The 128-bit Bluetooth Base UUID form of a 16-bit UUID, in wire order.
fn long(uuid: u16) -> Uuid {
    let mut bytes = [
        0xfb, 0x34, 0x9b, 0x5f, 0x80, 0x00, 0x00, 0x80, 0x00, 0x10, 0x00, 0x00, 0, 0, 0, 0,
    ];
    bytes[12..14].copy_from_slice(&uuid.to_le_bytes());
    Uuid::from_wire(&bytes).unwrap()
}

#[test]
fn ranks_services_for_narrower_discovery() {
    for (uuid, rank) in [
        (0x1812, 2),
        (0x180f, 1),
        (0x180a, 1),
        (0x1800, 1),
        (0x1801, 0),
        (0xfff0, 0),
    ] {
        assert_eq!(service_rank(uuid.into()), rank);
        assert_eq!(service_rank(long(uuid)), rank);
    }
}

#[test]
fn looks_up_valid_characteristic_value_handles() {
    let table = Table::new(vec![
        service(1, 10, 0x1801),
        Attribute::characteristic(2, 0x02, 2, 0x2b2a.into()).unwrap(),
        characteristic(4, long(0x2b2a), 0x02),
        descriptor(6, 0x2a19),
        characteristic(11, 0x2a4b, 0x02),
    ])
    .unwrap();
    assert_eq!(table.value_handle(0x2b2a), Some(5));
    assert_eq!(table.value_handle(0x2a19), None);
    assert_eq!(table.value_handle(0x2a4b), None);
}

#[test]
fn reads_standard_uuids_in_their_128_bit_form() {
    assert_eq!(long(0x2908).as_u16(), Some(0x2908));
    assert_eq!(long(0x2908).as_wire().len(), 16);
    // A saved service compares equal to a listing that reports the other width.
    assert_eq!(long(0x1812), Uuid::from(0x1812));
    assert_ne!(long(0x1812), Uuid::from(0x180f));
    assert!(
        Table::new(vec![service(1, 12, long(0x1812))])
            .unwrap()
            .primary_services()
            .eq([PrimaryService {
                start: 1,
                end: 12,
                uuid: 0x1812.into()
            }])
    );
    let rows = vec![
        service(1, 12, long(0x1812)),
        characteristic(2, long(0x2a4b), 0x02),
        characteristic(4, long(0x2a4d), 0x10),
        Attribute::descriptor(6, long(0x2902), &[]).unwrap(),
        Attribute::descriptor(7, long(0x2908), &[1, 1]).unwrap(),
    ];
    let handles = Table::new(rows).unwrap().interpret().unwrap();
    assert_eq!(
        handles.reports,
        [LayoutReport {
            service: 0,
            kind: ReportType::Input,
            id: 1,
            value: 5,
            properties: 0x10,
            cccd: 6
        }]
    );
}

#[test]
fn keeps_only_two_byte_report_reference_values() {
    let stored = |row: Attribute| row.stored_parts().2.to_vec();
    assert_eq!(stored(reference(7, &[1, 1])), [1, 1]);
    assert!(stored(reference(7, &[0; 20])).is_empty());
    assert!(stored(Attribute::descriptor(7, 0x2904.into(), &[1, 1]).unwrap()).is_empty());
}

#[test]
fn ignores_what_a_hid_service_does_not_need() {
    let usable = |extra: &[Attribute]| {
        Table::new([&hid(1, 0xffff)[..], &input(4, 1), extra].concat())
            .unwrap()
            .interpret()
            .unwrap()
    };
    // A declaration that does not decode, and a Protocol Mode that cannot be written.
    let handles = usable(&[
        Attribute::from_stored(9, &[0x03, 0x28], &[0x02, 0x0a, 0x00, 0x4a, 0x2a, 0x00], 0).unwrap(),
        characteristic(11, 0x2a4e, 0x02),
    ]);
    assert_eq!(handles.services[0].protocol_mode, None);
    assert_eq!(handles.reports.len(), 1);
    // The first writable Protocol Mode is kept.
    let handles = usable(&[
        characteristic(11, 0x2a4e, 0x02),
        characteristic(13, 0x2a4e, 0x08),
        characteristic(15, 0x2a4e, 0x04),
    ]);
    assert_eq!(
        handles.services[0].protocol_mode,
        Some(ProtocolMode {
            value: 14,
            properties: 0x08
        })
    );
}

#[test]
fn ignores_rows_outside_every_service() {
    let rows = [
        &[characteristic(1, 0x2a4d, 0x10), descriptor(3, 0x2902)][..],
        &hid(10, 20),
        &input(13, 1),
        &[characteristic(30, 0x2a19, 0x12), descriptor(32, 0x2902)],
    ]
    .concat();
    let handles = Table::new(rows).unwrap().interpret().unwrap();
    assert_eq!(handles.reports.len(), 1);
    assert!(handles.information.is_empty());
}
