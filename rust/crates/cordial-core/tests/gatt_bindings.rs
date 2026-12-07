use cordial_core::{
    bluetooth::{LayoutReport, ReportType},
    gatt::{Attribute, Table},
};

#[test]
fn report_binding_requires_reference_between_value_and_next_declaration() {
    let report = LayoutReport {
        service: 0,
        kind: ReportType::Input,
        id: 9,
        value: 5,
        properties: 0x10,
        cccd: 7,
    };
    for (reference, expected) in [(5, None), (6, Some((4, 6, [9, 1]))), (10, None)] {
        let table = Table::new(vec![
            Attribute::primary_service(1, 12, 0x1812.into()).unwrap(),
            Attribute::characteristic(2, 2, 3, 0x2a4b.into()).unwrap(),
            Attribute::characteristic(4, 0x10, 5, 0x2a4d.into()).unwrap(),
            Attribute::descriptor(7, 0x2902.into(), &[]).unwrap(),
            Attribute::characteristic(8, 0x10, 9, 0x2a4d.into()).unwrap(),
            Attribute::descriptor(reference, 0x2908.into(), &[9, 1]).unwrap(),
        ])
        .unwrap();
        assert_eq!(table.report_binding(report), expected);
    }
}
