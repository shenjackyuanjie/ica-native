use super::*;

#[test]
fn official_source_uses_only_a_positive_sender_or_signed_room_id() {
    let room = Room {
        account: 1,
        remote_id: -8,
        group: true,
        ..Default::default()
    };
    assert_eq!(
        Key::new(&room, None).unwrap().address(),
        "https://p.qlogo.cn/gh/8/8/0"
    );
    assert_eq!(
        Key::new(&room, Some(8)).unwrap().address(),
        "https://q1.qlogo.cn/g?b=qq&nk=8&s=140"
    );
    assert!(Key::new(&room, Some(-8)).is_none());
}

#[test]
fn visible_avatars_are_opt_in_deduplicated_and_discarded_on_disable_or_sign_out() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let avatars = Avatars::default();
    let get = |account| {
        avatars.get(
            &runtime,
            Arc::new(|| {}),
            &Room {
                account,
                remote_id: 42,
                ..Default::default()
            },
            None,
        )
    };
    assert!(get(1).is_none());
    assert!(avatars.0.borrow().is_none());
    avatars.set_enabled(true);
    assert!(get(1).is_none() && get(1).is_none());
    let (tx, rx) = oneshot::channel();
    {
        let mut state = avatars.0.borrow_mut();
        let pending = &mut state.as_mut().unwrap().pending;
        assert_eq!(pending.len(), 1);
        pending[0].result = rx;
    }
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(128, 128)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    tx.send(thumbnail(bytes.get_ref())).unwrap();
    assert_eq!(get(1).unwrap().size(), (96, 96));
    assert!(get(2).is_none());
    avatars.cancel(1);
    assert!(get(1).is_none());
    let jobs: Vec<_> = avatars
        .0
        .borrow()
        .as_ref()
        .unwrap()
        .pending
        .iter()
        .map(|p| p.abort.clone())
        .collect();
    avatars.set_enabled(false);
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(2), async {
            while jobs.iter().any(|job| !job.is_finished()) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    });
    assert!(get(2).is_none() && !avatars.enabled());
    avatars.set_enabled(true);
    assert!(get(1).is_none());
}
