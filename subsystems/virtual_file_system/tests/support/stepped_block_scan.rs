use super::*;
use core::{
    pin::pin,
    task::{Context, RawWaker, RawWakerVTable, Waker},
};
use task::test;

/// A waker with a data pointer, as an executor has.
fn task_waker() -> Waker {
    static VTABLE: RawWakerVTable =
        RawWakerVTable::new(|data| RawWaker::new(data, &VTABLE), |_| {}, |_| {}, |_| {});
    static DATA: u8 = 0;
    // SAFETY: no function of the table uses the data pointer.
    unsafe { Waker::from_raw(RawWaker::new((&raw const DATA).cast(), &VTABLE)) }
}

/// Write one block to a volume with an empty lookahead window. Return the
/// number of polls that did not complete the write.
async fn count_yields(suppressed: bool) -> usize {
    const FILE_COUNT: usize = 5;
    const FILE_SIZE: usize = 65_536;

    let (task, virtual_file_system) = initialize().await;
    let device = MemoryDevice::<512>::new_static(2048 * 512);
    let options = little_fs::Options::new(256);
    let card = little_fs::FileSystem::new_format(device, options).unwrap();
    virtual_file_system
        .mount_file_system(card, &"/first", task)
        .await
        .unwrap();
    for index in 0..FILE_COUNT {
        File::write_to_path(
            virtual_file_system,
            task,
            format!("/first/{index}").as_str(),
            &vec![7; FILE_SIZE],
        )
        .await
        .unwrap();
    }

    // A second mount of the same content does not know the free blocks.
    let card = little_fs::FileSystem::new(device, options).unwrap();
    virtual_file_system
        .mount_file_system(card, &"/second", task)
        .await
        .unwrap();
    let mut file = File::open(
        virtual_file_system,
        task,
        "/second/0",
        AccessFlags::Write.into(),
    )
    .await
    .unwrap();

    let waker = task_waker();
    let mut context = Context::from_waker(&waker);
    let suppression = suppressed.then(virtual_file_system::YieldSuppression::new);
    let mut yields = 0;
    {
        let mut write = pin!(file.write(&[8; 512]));
        while write
            .as_mut()
            .poll(&mut context)
            .map(Result::unwrap)
            .is_pending()
        {
            yields += 1;
            // The scan holds no lock between two steps.
            let statistics =
                task::block_on(virtual_file_system.get_statistics_for_task(task, &"/second/1"))
                    .unwrap();
            assert_eq!(statistics.size, FILE_SIZE as u64);
        }
    }
    drop(suppression);
    yields
}

#[test]
async fn block_scan_yields_between_two_steps_without_a_suppression() {
    // The files have 645 blocks, so the scan needs 320 reads or more.
    let yields = count_yields(false).await;
    assert!(yields >= 5, "{yields} yields");

    // The number of suppressions is global, so this is not a second test.
    assert_eq!(count_yields(true).await, 0);
}
