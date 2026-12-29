use core::assert_matches;

#[cfg(feature = "metrics")]
use crate::metrics::{
    ExecutorMetrics, ExecutorMetricsSlot, MetricsError, RuntimeMemory, TaskMetrics,
};

// Tests module - contains all Manager tests
extern crate std;

use super::*;
use crate::{EnvironmentVariable, Error, JoinHandle, signal::Signal, test, yield_now};
use alloc::{format, vec, vec::Vec};
use core::time::Duration;
use testing_support::CountingAllocator;
use users::{GroupIdentifier, UserIdentifier};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

fn initialize() -> &'static Manager {
    crate::manager::test_manager()
}

fn get_instance() -> &'static Manager {
    initialize()
}

#[test(task_path = crate)]
async fn test_get_task_name() {
    let manager = initialize();

    let task_name = "Test Task";
    let task = manager.get_current_task_identifier().await;

    let spawner = manager.get_spawner(task).unwrap();

    let _ = manager
        .spawn(task, task_name, Some(spawner), async move |task| {
            assert_eq!(get_instance().get_name(task).unwrap(), task_name);
        })
        .await
        .unwrap()
        .0
        .join()
        .await;
}

#[test(task_path = crate)]
async fn test_set_get_owner() {
    let manager = initialize();

    let task = manager.get_current_task_identifier().await;

    // Set user and group to root
    manager.set_user(task, UserIdentifier::ROOT).unwrap();
    manager.set_group(task, GroupIdentifier::ROOT).unwrap();

    assert_eq!(get_instance().get_user(task).unwrap(), UserIdentifier::ROOT);
    assert_eq!(
        get_instance().get_group(task).unwrap(),
        GroupIdentifier::ROOT
    );
}

#[test(task_path = crate)]
async fn test_get_current_task_identifier() {
    let manager = initialize();

    let task = manager.get_current_task_identifier().await;

    let spawner = manager.get_spawner(task).unwrap();

    manager
        .spawn(task, "Current Task", Some(spawner), async move |task| {
            assert_eq!(get_instance().get_current_task_identifier().await, task);
        })
        .await
        .unwrap()
        .0
        .join()
        .await;
}

#[test(task_path = crate)]
async fn test_task_owner_inheritance() {
    let manager = initialize();

    let task = manager.get_current_task_identifier().await;
    let user_identifier = UserIdentifier::new(123);
    let group_identifier = GroupIdentifier::new(456);

    manager.set_user(task, user_identifier).unwrap();
    manager.set_group(task, group_identifier).unwrap();

    // Get the spawner of the current task
    let spawner = manager.get_spawner(task).unwrap();

    // Spawn first task that verifies inheritance
    manager
        .spawn(task, "Task 1", Some(spawner), async move |task_1| {
            assert_eq!(get_instance().get_user(task_1).unwrap(), user_identifier);
            assert_eq!(get_instance().get_group(task_1).unwrap(), group_identifier);

            // Get the spawner of Task_1 to inherit to Task_2
            let task_1_spawner = get_instance().get_spawner(task_1).unwrap();

            // Spawn second task as a child of the first task
            let _ = manager
                .spawn(
                    task_1,
                    "Task 2",
                    Some(task_1_spawner),
                    async move |task_2| {
                        // Verify that the child task inherits the user and group
                        assert_eq!(get_instance().get_user(task_2).unwrap(), user_identifier);
                        assert_eq!(get_instance().get_group(task_2).unwrap(), group_identifier);

                        // This task has no nested calls to Spawn
                    },
                )
                .await
                .unwrap()
                .0
                .join()
                .await;
        })
        .await
        .unwrap()
        .0
        .join()
        .await;
}

#[test(task_path = crate)]
async fn test_environment_variables() {
    let manager = initialize();

    let task_identifier = manager.get_current_task_identifier().await;
    let name = "Key";
    let value = "Value";

    manager
        .set_environment_variable(task_identifier, name, value)
        .unwrap();
    assert_eq!(
        manager
            .get_environment_variable(task_identifier, name)
            .unwrap()
            .get_value(),
        value
    );
    manager
        .remove_environment_variable(task_identifier, name)
        .unwrap();
    assert!(
        manager
            .get_environment_variable(task_identifier, name)
            .is_err()
    );
}

#[test(task_path = crate)]
async fn test_environment_batch_replaces_existing_names() {
    let manager = initialize();
    let task = manager.get_current_task_identifier().await;
    manager
        .set_environment_variable(task, "BatchKey", "old")
        .unwrap();
    manager
        .set_environment_variable(task, "Unchanged", "keep")
        .unwrap();

    manager
        .set_environment_variables(
            task,
            &[
                ("BatchKey", "first"),
                ("NewKey", "new"),
                ("BatchKey", "last"),
            ],
        )
        .unwrap();

    let variables = manager.get_environment_variables(task).unwrap();
    assert_eq!(
        variables
            .iter()
            .filter(|variable| variable.get_name() == "BatchKey")
            .map(EnvironmentVariable::get_value)
            .collect::<Vec<_>>(),
        ["last"]
    );
    for (name, value) in [("NewKey", "new"), ("Unchanged", "keep")] {
        assert_eq!(
            manager
                .get_environment_variable(task, name)
                .unwrap()
                .get_value(),
            value
        );
    }
}

#[test(task_path = crate)]
async fn test_environment_replacement() {
    let manager = initialize();

    let task = manager.get_current_task_identifier().await;
    manager.set_environment_variable(task, "Old", "1").unwrap();
    let spawner = manager.get_spawner(task).unwrap();
    manager
        .spawn(task, "Replaced", Some(spawner), async move |child| {
            let manager = get_instance();
            // The child starts with a copy of its parent's environment.
            assert_eq!(
                manager
                    .get_environment_variable(child, "Old")
                    .unwrap()
                    .get_value(),
                "1"
            );
            // An explicit list replaces it. Later entries win and the parent is unaffected.
            manager
                .replace_environment_variables(
                    child,
                    vec![
                        EnvironmentVariable::new("A", "1"),
                        EnvironmentVariable::new("B", "2"),
                        EnvironmentVariable::new("A", "3"),
                    ],
                )
                .unwrap();
            assert!(manager.get_environment_variable(child, "Old").is_err());
            assert_eq!(
                manager
                    .get_environment_variable(child, "A")
                    .unwrap()
                    .get_value(),
                "3"
            );
            assert_eq!(manager.get_environment_variables(child).unwrap().len(), 2);
            manager
                .replace_environment_variables(child, Vec::new())
                .unwrap();
            assert!(manager.get_environment_variables(child).unwrap().is_empty());
            assert!(
                manager
                    .replace_environment_variables(
                        TaskIdentifier::new(TaskIdentifier::MAXIMUM),
                        Vec::new()
                    )
                    .is_err()
            );
        })
        .await
        .unwrap()
        .0
        .join()
        .await;
    assert_eq!(
        manager
            .get_environment_variable(task, "Old")
            .unwrap()
            .get_value(),
        "1"
    );
    manager.remove_environment_variable(task, "Old").unwrap();
}

#[test(task_path = crate)]
async fn test_system_environment_variable() {
    let manager = initialize();
    let root = manager.get_current_task_identifier().await;
    assert_eq!(root, Manager::ROOT_TASK_IDENTIFIER);
    let value = async |task| {
        manager
            .get_environment_variable(task, "System")
            .ok()
            .map(|variable| alloc::string::String::from(variable.get_value()))
    };

    // Tasks without the variable follow the root task, which has none.
    let without = manager.register(root, "Without").unwrap();
    manager.set_system_environment_variable("System", "1");
    assert_eq!(value(root).await.as_deref(), Some("1"));
    assert_eq!(value(without).await.as_deref(), Some("1"));

    // A new task inherits the value; a task with its own value keeps it.
    let follower = manager.register(without, "Follower").unwrap();
    let own = manager.register(root, "Own").unwrap();
    manager
        .set_environment_variable(own, "System", "mine")
        .unwrap();
    let later = manager.register(root, "Later").unwrap();
    manager
        .remove_environment_variable(later, "System")
        .unwrap();
    manager.set_system_environment_variable("System", "2");
    assert_eq!(value(root).await.as_deref(), Some("2"));
    assert_eq!(value(without).await.as_deref(), Some("2"));
    assert_eq!(value(follower).await.as_deref(), Some("2"));
    assert_eq!(value(own).await.as_deref(), Some("mine"));
    // Once the root task has a value, a task without one is not updated.
    assert_eq!(value(later).await, None);
    // Other variables are unaffected.
    assert_eq!(
        manager.get_environment_variables(follower).unwrap().len(),
        1
    );
}

#[test(task_path = crate)]
async fn test_environment_variable_inheritance() {
    let manager = initialize();

    let task = manager.get_current_task_identifier().await;

    get_instance()
        .set_environment_variable(task, "Key", "Value")
        .unwrap();

    // Get the spawner of the current task
    let spawner = manager.get_spawner(task).unwrap();

    // Then spawn the grandchild task with the returned task ID
    manager
        .spawn(task, "Grand child Task", Some(spawner), async move |task| {
            assert_eq!(
                get_instance()
                    .get_environment_variable(task, "Key")
                    .unwrap()
                    .get_value(),
                "Value"
            );
        })
        .await
        .unwrap()
        .0
        .join()
        .await;
}

#[test(task_path = crate)]
async fn test_join_handle() {
    let manager = initialize();

    let task = manager.get_current_task_identifier().await;

    let spawner = manager.get_spawner(task).unwrap();
    let join_handle = manager
        .spawn(task, "Task with join handle", Some(spawner), async |_| 42)
        .await
        .unwrap();
    assert_eq!(join_handle.0.join().await, 42);
}

#[test(task_path = crate)]
async fn test_set_user() {
    let manager = initialize();

    let task = manager.get_current_task_identifier().await;

    let user = UserIdentifier::new(123); // Assuming UserIdentifier is i32 for example

    manager.set_user(task, user).unwrap();

    assert_eq!(manager.get_user(task).unwrap(), user);
}

#[test(task_path = crate)]
async fn only_a_task_of_root_passes_the_root_check() {
    let manager = initialize();
    let task = manager.get_current_task_identifier().await;
    let ended = manager.register(task, "Ended").unwrap();
    manager.unregister(ended).unwrap();

    assert_eq!(manager.require_root(task), Ok(()));
    manager.set_user(task, UserIdentifier::new(1000)).unwrap();
    assert_eq!(
        manager.require_root(task),
        Err(Error::OperationNotPermitted)
    );
    assert_eq!(
        manager.require_root(ended),
        Err(Error::InvalidTaskIdentifier)
    );
}

#[test(task_path = crate)]
async fn test_set_group() {
    let manager = initialize();

    let task = manager.get_current_task_identifier().await;

    let group = GroupIdentifier::new(456); // Assuming GroupIdentifier is i32 for example

    manager.set_group(task, group).unwrap();

    assert_eq!(manager.get_group(task).unwrap(), group);
}

#[cfg_attr(miri, ignore = "the timer queue of Embassy, see core#1726")]
#[test(task_path = crate)]
async fn test_signal() {
    let manager = initialize();

    let task = manager.get_current_task_identifier().await;

    let spawner = manager.get_spawner(task).unwrap();

    let (child_handle, child_identifier) = manager
        .spawn(task, "Task with signal", Some(spawner), async |task| {
            Manager::sleep(Duration::from_millis(10)).await; // Allow the parent task to set signals

            assert_eq!(
                get_instance().peek_signal(task).unwrap(),
                Some(Signal::Hangup)
            );

            assert_eq!(
                get_instance().pop_signal(task).unwrap(),
                Some(Signal::Hangup)
            );

            assert_eq!(
                get_instance().peek_signal(task).unwrap(),
                Some(Signal::Kill)
            );

            assert_eq!(get_instance().pop_signal(task).unwrap(), Some(Signal::Kill));
        })
        .await
        .unwrap();

    get_instance()
        .send_signal(child_identifier, Signal::Kill)
        .unwrap();

    get_instance()
        .send_signal(child_identifier, Signal::Hangup)
        .unwrap();

    // Wait for the task to finish
    child_handle.join().await;
}

#[test(task_path = crate)]
async fn spawner_identifiers_reuse_the_lowest_free_value() {
    let manager = alloc::boxed::Box::leak(alloc::boxed::Box::new(Manager::new()));
    let local = unsafe { embassy_executor::Spawner::for_current_executor().await };
    let identifiers: Vec<_> = (0..3)
        .map(|_| manager.register_spawner(local).unwrap())
        .collect();
    assert_eq!(identifiers, [0, 1, 2]);
    manager.unregister_spawner(1).unwrap();
    manager.unregister_spawner(0).unwrap();
    assert_eq!(manager.register_spawner(local).unwrap(), 0);
    assert_eq!(manager.register_spawner(local).unwrap(), 1);
    assert_eq!(manager.register_spawner(local).unwrap(), 3);
    assert_matches!(
        manager.unregister_spawner(4),
        Err(Error::NoSpawnerAvailable)
    );
}

#[test(task_path = crate)]
async fn task_identifiers_reuse_the_lowest_free_value_in_order() {
    let manager = alloc::boxed::Box::leak(alloc::boxed::Box::new(Manager::new()));
    let root = manager
        .register(Manager::ROOT_TASK_IDENTIFIER, "root")
        .unwrap();
    assert_eq!(root, Manager::ROOT_TASK_IDENTIFIER);
    let children: Vec<_> = (0..4)
        .map(|index| manager.register(root, &format!("child {index}")).unwrap())
        .collect();
    assert_eq!(children, [1, 2, 3, 4].map(TaskIdentifier::new));
    manager.unregister(TaskIdentifier::new(3)).unwrap();
    manager.unregister(TaskIdentifier::new(1)).unwrap();
    assert_eq!(
        manager.register(root, "first").unwrap(),
        TaskIdentifier::new(1)
    );
    assert_eq!(
        manager.register(root, "second").unwrap(),
        TaskIdentifier::new(3)
    );
    assert_eq!(
        manager.register(root, "third").unwrap(),
        TaskIdentifier::new(5)
    );
    // The root task is its own parent, so it is listed first.
    assert_eq!(
        manager.get_children(root).unwrap(),
        [0, 1, 2, 3, 4, 5].map(TaskIdentifier::new)
    );
    assert_eq!(manager.get_name(TaskIdentifier::new(3)).unwrap(), "second");

    // The root identifier stays reserved after the root task exits.
    manager.unregister(root).unwrap();
    assert_eq!(manager.get_parent(TaskIdentifier::new(2)).unwrap(), root);
    assert_eq!(
        manager
            .register(TaskIdentifier::new(2), "after root")
            .unwrap(),
        TaskIdentifier::new(6)
    );
    assert!(matches!(
        manager.unregister(root),
        Err(Error::InvalidTaskIdentifier)
    ));
}

#[test(task_path = crate)]
async fn a_task_gets_another_name() {
    let manager = initialize();
    let task = manager.get_current_task_identifier().await;
    manager.set_name(task, "package".into()).unwrap();
    assert_eq!(manager.get_name(task).unwrap(), "package");
    assert_eq!(
        manager.set_name(TaskIdentifier::new(999), "package".into()),
        Err(Error::InvalidTaskIdentifier)
    );
}

#[test(task_path = crate)]
async fn test_spawn() {
    let manager = initialize();

    let task_name = "Child Task";
    let task = manager.get_current_task_identifier().await;

    let spawner = manager.get_spawner(task).unwrap();

    let _ = manager
        .spawn(task, task_name, Some(spawner), async |_| {})
        .await
        .unwrap()
        .0
        .join()
        .await;
}

#[test(task_path = crate)]
async fn spawn_future_holds_the_closure_one_time() {
    const CLOSURE_SIZE: usize = 1024;

    let manager = initialize();
    let task = manager.get_current_task_identifier().await;
    let captured = [0_u8; CLOSURE_SIZE];

    let future = manager.spawn(task, "Large closure", None, async move |_| captured[0]);

    let size = size_of_val(&future);
    assert!(
        size < 2 * CLOSURE_SIZE,
        "the future of `spawn` has {size} bytes for a closure of {CLOSURE_SIZE} bytes"
    );
    assert_eq!(future.await.unwrap().0.join().await, 0);
}

#[test(task_path = crate)]
async fn test_get_parent() {
    let manager = initialize();

    let root_task = manager.get_current_task_identifier().await;
    let spawner = manager.get_spawner(root_task).unwrap();

    let (child_handle, _child_task) = manager
        .spawn(
            root_task,
            "Child Task",
            Some(spawner),
            async move |child_task| {
                // Test that child task's parent is the root task
                assert_eq!(get_instance().get_parent(child_task).unwrap(), root_task);
            },
        )
        .await
        .unwrap();

    child_handle.join().await;
}

#[cfg_attr(miri, ignore = "the timer queue of Embassy, see core#1726")]
#[test(task_path = crate)]
async fn test_get_children() {
    let manager = initialize();

    let root_task = manager.get_current_task_identifier().await;
    let spawner = manager.get_spawner(root_task).unwrap();

    // Spawn first child
    let (child1_handle, child1_task) = manager
        .spawn(root_task, "Child Task 1", Some(spawner), async move |_| {
            Manager::sleep(core::time::Duration::from_millis(50)).await;
        })
        .await
        .unwrap();

    // Spawn second child
    let (child2_handle, child2_task) = manager
        .spawn(root_task, "Child Task 2", Some(spawner), async move |_| {
            Manager::sleep(core::time::Duration::from_millis(50)).await;
        })
        .await
        .unwrap();

    // Check that root task contains both children
    let children = manager.get_children(root_task).unwrap();
    assert!(children.contains(&child1_task));
    assert!(children.contains(&child2_task));

    // Wait for children to complete
    child1_handle.join().await;
    child2_handle.join().await;

    // After children complete, they should no longer be in the children list
    let final_children = manager.get_children(root_task).unwrap();
    assert!(!final_children.contains(&child1_task));
    assert!(!final_children.contains(&child2_task));
}

#[ignore]
#[test(task_path = crate)]
async fn test_get_children_with_nested_tasks() {
    let manager = initialize();

    let root_task = manager.get_current_task_identifier().await;
    let spawner = manager.get_spawner(root_task).unwrap();

    let (parent_handle, _parent_task) = manager
        .spawn(
            root_task,
            "Parent Task",
            Some(spawner),
            async move |parent_task| {
                let parent_spawner = get_instance().get_spawner(parent_task).unwrap();

                // Parent task should initially have no children
                let initial_children = get_instance().get_children(parent_task).unwrap();
                assert_eq!(initial_children.len(), 0);

                // Spawn child from parent task
                let (child_handle, child_task) = get_instance()
                    .spawn(
                        parent_task,
                        "Nested Child",
                        Some(parent_spawner),
                        async move |child_task| {
                            // Verify parent-child relationship
                            assert_eq!(get_instance().get_parent(child_task).unwrap(), parent_task);
                        },
                    )
                    .await
                    .unwrap();

                yield_now().await; // Yield to allow child task to start

                // Parent should now have one child
                let children = get_instance().get_children(parent_task).unwrap();
                assert_eq!(children.len(), 1);
                assert!(children.contains(&child_task));

                child_handle.join().await;
            },
        )
        .await
        .unwrap();

    parent_handle.join().await;
}

#[test(task_path = crate)]
async fn test_get_parent_invalid_task() {
    let manager = initialize();

    // Test with an invalid task identifier
    let invalid_task = TaskIdentifier::new(TaskIdentifier::MAXIMUM);
    let result = manager.get_parent(invalid_task);

    assert!(result.is_err());
}

#[test(task_path = crate)]
async fn test_get_children_invalid_task() {
    let manager = initialize();

    // Test with an invalid task identifier
    let invalid_task = TaskIdentifier::new(TaskIdentifier::MAXIMUM);
    let result = manager.get_children(invalid_task);

    // get_children should return an empty vector for invalid task
    // since it filters by parent, not checking if the task exists
    assert!(result.is_ok());
    assert_eq!(result.unwrap().len(), 0);
}

#[test(task_path = crate)]
async fn test_root_task_parent() {
    let manager = initialize();

    let root_task = manager.get_current_task_identifier().await;

    // Root task should be its own parent
    let parent = manager.get_parent(root_task).unwrap();
    assert_eq!(parent, Manager::ROOT_TASK_IDENTIFIER);
}

#[cfg_attr(miri, ignore = "the timer queue of Embassy, see core#1726")]
#[test(task_path = crate)]
async fn test_multiple_generation_relationships() {
    let manager = initialize();

    let root_task = manager.get_current_task_identifier().await;
    let spawner = manager.get_spawner(root_task).unwrap();

    let (level1_handle, level1_task) = manager
        .spawn(
            root_task,
            "Level 1 Task",
            Some(spawner),
            async move |level1_task| {
                // Verify Level 1 parent is root
                assert_eq!(get_instance().get_parent(level1_task).unwrap(), root_task);

                let level1_spawner = get_instance().get_spawner(level1_task).unwrap();

                let (level2_handle, level2_task) = get_instance()
                    .spawn(
                        level1_task,
                        "Level 2 Task",
                        Some(level1_spawner),
                        async move |level2_task| {
                            // Verify Level 2 parent is Level 1
                            assert_eq!(
                                get_instance().get_parent(level2_task).unwrap(),
                                level1_task
                            );

                            let level2_spawner = get_instance().get_spawner(level2_task).unwrap();

                            let (level3_handle, level3_task) = get_instance()
                                .spawn(
                                    level2_task,
                                    "Level 3 Task",
                                    Some(level2_spawner),
                                    async move |level3_task| {
                                        // Verify Level 3 parent is Level 2
                                        assert_eq!(
                                            get_instance().get_parent(level3_task).unwrap(),
                                            level2_task
                                        );
                                        crate::sleep(Duration::from_millis(50)).await;
                                    },
                                )
                                .await
                                .unwrap();

                            // Level 2 should have Level 3 as child
                            let level2_children = get_instance().get_children(level2_task).unwrap();
                            assert!(level2_children.contains(&level3_task));

                            level3_handle.join().await;
                        },
                    )
                    .await
                    .unwrap();

                // Level 1 should have Level 2 as child
                let level1_children = get_instance().get_children(level1_task).unwrap();
                assert!(level1_children.contains(&level2_task));

                level2_handle.join().await;
            },
        )
        .await
        .unwrap();

    // Root should have Level 1 as child
    let root_children = manager.get_children(root_task).unwrap();
    assert!(root_children.contains(&level1_task));

    level1_handle.join().await;
}

#[test(task_path = crate)]
async fn test_register_spawner() {
    let manager = initialize();

    // Get current task and its spawner
    let current_task = manager.get_current_task_identifier().await;
    let current_spawner_id = manager.get_spawner(current_task).unwrap();

    // We can't easily create new spawners in tests due to lifetime requirements,
    // but we can test the registration logic by verifying the current spawner exists
    // and testing error conditions

    // Verify the current spawner ID is valid
    assert!(current_spawner_id != usize::MAX);

    // Test that we can unregister and re-register spawners
    // Note: We can't actually unregister the current spawner as it would break the test
    // So we test the error path instead
    let invalid_spawner_id = 99999;
    let result = manager.unregister_spawner(invalid_spawner_id);
    assert!(result.is_err());
    assert_matches!(result.unwrap_err(), Error::NoSpawnerAvailable);
}

#[test(task_path = crate)]
async fn test_unregister_spawner() {
    let manager = initialize();

    // Test unregistering a non-existent spawner
    let invalid_spawner_id = 99999;
    let result = manager.unregister_spawner(invalid_spawner_id);
    assert!(result.is_err());
    assert_matches!(result.unwrap_err(), Error::NoSpawnerAvailable);

    // Test unregistering the same spawner twice
    let second_result = manager.unregister_spawner(invalid_spawner_id);
    assert!(second_result.is_err());
    assert_matches!(second_result.unwrap_err(), Error::NoSpawnerAvailable);
}

#[test(task_path = crate)]
async fn test_unregister_nonexistent_spawner() {
    let manager = initialize();

    // Try to unregister a nonexistent spawner
    let invalid_id = 99999;
    let result = manager.unregister_spawner(invalid_id);

    assert!(result.is_err());
    assert_matches!(result.unwrap_err(), Error::NoSpawnerAvailable);
}

#[test(task_path = crate)]
async fn test_register_multiple_spawners() {
    let manager = initialize();

    // Test the ID assignment logic by checking the current spawner
    let current_task = manager.get_current_task_identifier().await;
    let current_spawner_id = manager.get_spawner(current_task).unwrap();

    // The spawner ID should be valid
    assert!(current_spawner_id != usize::MAX);

    // Test that invalid spawner IDs are handled correctly
    let invalid_ids = [99999, usize::MAX, 12345];
    for invalid_id in invalid_ids {
        let result = manager.unregister_spawner(invalid_id);
        assert!(result.is_err());
        assert_matches!(result.unwrap_err(), Error::NoSpawnerAvailable);
    }
}

//#[Test(task_path = crate)]
async fn _test_spawner_load_balancing() {
    let manager = initialize();

    // Test the load balancing behavior by checking how tasks are distributed
    // Since we can't easily create multiple spawners in tests, we test that
    // the Select_best_spawner function works with the available spawners

    let parent_task = manager.get_current_task_identifier().await;
    let current_spawner = manager.get_spawner(parent_task).unwrap();

    // Spawn multiple tasks and verify they all get valid spawner assignments
    let mut handles = Vec::new();

    for i in 0..4 {
        let task_name = format!("Load Balance Task {i}");
        let (handle, _) = manager
            .spawn(parent_task, &task_name, None, async move |task| {
                Manager::sleep(core::time::Duration::from_millis(10)).await;
                get_instance().get_spawner(task).unwrap()
            })
            .await
            .unwrap();

        handles.push(handle);
    }

    // Wait for all tasks to complete and collect their spawner IDs
    let mut used_spawners = Vec::new();
    for handle in handles {
        let spawner_used = handle.join().await;
        used_spawners.push(spawner_used);
    }

    // Verify that all tasks got valid spawner assignments
    for spawner_id in used_spawners {
        assert!(
            spawner_id != usize::MAX,
            "All tasks should get valid spawner IDs"
        );
        // Verify they're using a reasonable spawner (could be the current one or another valid one)
        assert!(
            spawner_id == current_spawner || spawner_id < 1000,
            "Spawner ID should be reasonable"
        );
    }
}

#[test(task_path = crate)]
async fn test_get_spawner_invalid_task() {
    let manager = initialize();

    // Test with an invalid task identifier
    let invalid_task = TaskIdentifier::new(TaskIdentifier::MAXIMUM);
    let result = manager.get_spawner(invalid_task);

    assert!(result.is_err());
    assert_matches!(result.unwrap_err(), Error::InvalidTaskIdentifier);
}

#[test(task_path = crate)]
async fn test_get_spawner_valid_task() {
    let manager = initialize();

    let task = manager.get_current_task_identifier().await;
    let spawner_result = manager.get_spawner(task);

    // Root task should have a spawner
    assert!(spawner_result.is_ok());
}

#[test(task_path = crate)]
async fn test_spawner_with_explicit_selection() {
    let manager = initialize();

    let parent_task = manager.get_current_task_identifier().await;
    let current_spawner_id = manager.get_spawner(parent_task).unwrap();

    // Spawn task with explicitly selected spawner
    let (handle, _) = manager
        .spawn(
            parent_task,
            "Explicit Spawner Task",
            Some(current_spawner_id),
            async move |task| get_instance().get_spawner(task).unwrap(),
        )
        .await
        .unwrap();

    let used_spawner = handle.join().await;
    assert_eq!(used_spawner, current_spawner_id);
}

#[test(task_path = crate)]
async fn test_spawner_with_invalid_selection() {
    let manager = initialize();

    let parent_task = manager.get_current_task_identifier().await;
    let invalid_spawner = 99999;

    // Try to spawn task with invalid spawner ID
    let result = manager
        .spawn(
            parent_task,
            "Invalid Spawner Task",
            Some(invalid_spawner),
            async |_| {},
        )
        .await;

    assert!(result.is_err());
    if let Err(error) = result {
        assert_matches!(error, Error::InvalidSpawnerIdentifier);
    }
}

#[test(task_path = crate)]
async fn test_spawner_reuse_after_unregister() {
    let manager = initialize();

    // Test the ID reuse behavior by testing with invalid spawner IDs
    // Since we can't easily create new spawners in tests, we verify the
    // error handling behavior of the spawner management system

    // Test unregistering non-existent spawners
    let invalid_spawner_id = 99999;
    let result1 = manager.unregister_spawner(invalid_spawner_id);
    assert!(result1.is_err());
    assert_matches!(result1.unwrap_err(), Error::NoSpawnerAvailable);

    // Test that the same invalid ID consistently fails
    let result2 = manager.unregister_spawner(invalid_spawner_id);
    assert!(result2.is_err());
    assert_matches!(result2.unwrap_err(), Error::NoSpawnerAvailable);

    // Verify that valid spawner operations still work
    let current_task = manager.get_current_task_identifier().await;
    let current_spawner = manager.get_spawner(current_task).unwrap();
    assert!(current_spawner != usize::MAX);
}

#[test(task_path = crate)]
async fn authority_tracks_user_and_rejects_reused_task_identifier() {
    let manager = Manager::new();
    let root = manager.get_current_task_identifier().await;
    let child = manager.register(root, "authority").unwrap();
    let authority = manager.authority(child).unwrap();
    assert_eq!(authority.user().unwrap(), UserIdentifier::ROOT);
    let user = UserIdentifier::new(123);
    manager.set_user(child, user).unwrap();
    assert_eq!(authority.user().unwrap(), user);
    manager.unregister(child).unwrap();
    assert!(authority.user().is_err());
    let replacement = manager.register(root, "replacement").unwrap();
    assert_eq!(replacement, child);
    assert_eq!(manager.get_user(replacement).unwrap(), UserIdentifier::ROOT);
    assert!(authority.user().is_err());
    assert_eq!(
        manager.authority(replacement).unwrap().user().unwrap(),
        UserIdentifier::ROOT
    );
}

#[test(task_path = crate)]
async fn granted_identity_is_inherited_and_never_cleared() {
    let manager = Manager::new();
    let root = manager.get_current_task_identifier().await;
    let launcher = manager.register(root, "launcher").unwrap();
    let launched = manager.register(launcher, "launched").unwrap();
    let user = UserIdentifier::new(123);
    let group = GroupIdentifier::new(456);

    assert!(!manager.is_identity_granted(launched).unwrap());
    manager.grant_identity(launched, user, group).unwrap();
    assert_eq!(manager.get_user(launched).unwrap(), user);
    assert_eq!(manager.get_group(launched).unwrap(), group);
    assert!(manager.is_identity_granted(launched).unwrap());
    // Only the launched task: its parent and the root are not marked.
    assert!(!manager.is_identity_granted(launcher).unwrap());
    assert!(!manager.is_identity_granted(root).unwrap());

    // Every task it spawns afterwards inherits the mark, and keeps it once
    // its ancestors have exited and it has been reparented to the root task.
    let child = manager.register(launched, "child").unwrap();
    manager.unregister(launched).unwrap();
    let grandchild = manager.register(child, "grandchild").unwrap();
    manager.unregister(child).unwrap();
    assert_eq!(manager.get_parent(grandchild).unwrap(), root);
    assert!(manager.is_identity_granted(grandchild).unwrap());

    // Changing the identity again does not clear it.
    manager.set_user(grandchild, UserIdentifier::ROOT).unwrap();
    manager
        .set_group(grandchild, GroupIdentifier::ROOT)
        .unwrap();
    assert!(manager.is_identity_granted(grandchild).unwrap());

    // A task spawned by an unmarked task is not marked, even when it reuses
    // the numeric identifier of a marked task that exited.
    let sibling = manager.register(launcher, "sibling").unwrap();
    assert!([launched, child].contains(&sibling));
    assert!(!manager.is_identity_granted(sibling).unwrap());

    // The identity of a service sets no mark, and it clears none.
    let service = UserIdentifier::SERVICE_MINIMUM;
    manager.grant_identity(sibling, service, group).unwrap();
    assert_eq!(manager.get_user(sibling).unwrap(), service);
    assert!(!manager.is_identity_granted(sibling).unwrap());
    manager.grant_identity(grandchild, service, group).unwrap();
    assert!(manager.is_identity_granted(grandchild).unwrap());
}

#[test(task_path = crate)]
async fn task_count_tracks_registration_and_completion() {
    let manager = initialize();
    let parent = manager.get_current_task_identifier().await;
    let before = manager.get_task_count();
    let release = portable_atomic_util::Arc::new(embassy_sync::signal::Signal::<
        embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex,
        (),
    >::new());
    let child_release = release.clone();
    let (child, _) = manager
        .spawn(parent, "counted", None, move |_| async move {
            child_release.wait().await
        })
        .await
        .unwrap();
    assert_eq!(manager.get_task_count(), before + 1);
    release.signal(());
    child.join().await;
    // Join completion is signalled before task unregistration finishes.
    for _ in 0..100 {
        if manager.get_task_count() == before {
            return;
        }
        crate::sleep(Duration::from_millis(1)).await;
    }
    assert_eq!(manager.get_task_count(), before);
}

#[test(task_path = crate)]
async fn utf8_names_and_failed_spawn_are_transactional() {
    let manager = initialize();
    let root = manager.get_current_task_identifier().await;
    let before = manager.get_task_count();
    assert!(
        manager
            .spawn(root, "invalid", Some(usize::MAX), async |_| {})
            .await
            .is_err()
    );
    assert_eq!(manager.get_task_count(), before);
    let name = "abcdefghijklmnopqrstuvé終";
    let child = manager.register(root, name).unwrap();
    assert_eq!(manager.get_name(child).unwrap(), name);
    manager.unregister(child).unwrap();
}

#[std::prelude::v1::test]
fn identity_outside_embassy_is_fallible() {
    assert_eq!(
        crate::block_on(Manager::get_current_internal_identifier()),
        Err(Error::ThreadNotRegistered)
    );
    assert_eq!(
        crate::block_on(Manager::new().try_get_current_task_identifier()),
        Err(Error::ThreadNotRegistered)
    );
    fn assert_traits<T: Send + Sync>() {}
    assert_traits::<Manager>();
    assert_traits::<JoinHandle<core::cell::Cell<u32>>>();
}

#[test(task_path = crate)]
async fn unknown_embassy_task_cannot_replace_root() {
    let manager = initialize();
    let root = manager.get_current_task_identifier().await;
    let authority = manager.authority(root).unwrap();
    manager
        .set_environment_variable(root, "root", "preserved")
        .unwrap();
    let (done, signal) = JoinHandle::new();
    let pool = alloc::boxed::Box::leak(alloc::boxed::Box::new(embassy_executor::raw::TaskPool::<
        _,
        1,
    >::new()));
    let token = pool
        .spawn(move || async move {
            assert_eq!(
                manager.try_get_current_task_identifier().await,
                Err(Error::ThreadNotRegistered)
            );
            signal.signal(());
        })
        .unwrap();
    // This test's waker has already been checked by the manager.
    unsafe { embassy_executor::Spawner::for_current_executor().await }.spawn(token);
    done.join().await;
    assert_eq!(authority.user().unwrap(), UserIdentifier::ROOT);
    assert_eq!(
        manager
            .get_environment_variable(root, "root")
            .unwrap()
            .get_value(),
        "preserved"
    );
    assert_eq!(manager.get_current_task_identifier().await, root);
}

#[test(task_path = crate)]
async fn storage_is_reused_and_future_captures_are_dropped() {
    // A private manager: tasks of concurrent tests on the shared manager
    // would occupy its slots and force new ones to be allocated.
    let manager: &'static Manager = alloc::boxed::Box::leak(alloc::boxed::Box::new(Manager::new()));
    let local = unsafe { embassy_executor::Spawner::for_current_executor().await };
    manager.register_spawner(local).unwrap();
    let root = manager.get_current_task_identifier().await;
    let capture = portable_atomic_util::Arc::new(());
    // Warm the slot vector and BTreeMap nodes before counting steady state.
    manager
        .spawn(root, "warm", None, async |_| {})
        .await
        .unwrap()
        .0
        .join()
        .await;
    let before = manager.with(|inner| inner.slots.len());
    // Miri is far slower, and a few tasks already reuse the storage.
    let spawns = if cfg!(miri) { 20 } else { 1000 };
    let before_counts = CountingAllocator::counts();
    for _ in 0..spawns {
        let capture = capture.clone();
        manager
            .spawn(root, "reused", None, move |id| async move {
                assert_eq!(manager.get_current_task_identifier().await, id);
                drop(capture);
            })
            .await
            .unwrap()
            .0
            .join()
            .await;
    }
    let (allocations, retained) = CountingAllocator::counts().since(before_counts);
    #[cfg(not(all(feature = "profiling", target_os = "linux")))]
    assert_eq!(retained, 0, "completed tasks retained heap bytes");
    // Profiling keeps a bounded history of finished tasks, not one per spawn.
    #[cfg(all(feature = "profiling", target_os = "linux"))]
    assert!(
        retained < 32 * 1024,
        "profiling retained {retained} bytes for {spawns} completed tasks"
    );
    assert_eq!(portable_atomic_util::Arc::strong_count(&capture), 1);
    let slots = manager.with(|inner| inner.slots.len());
    assert_eq!(slots, before);
    assert!(slots <= 4, "sequential spawning grew storage to {slots}");
    std::println!(
        "slot_size={} retained_slots={slots} sequential_spawns={spawns} allocations={allocations} retained_bytes={retained}",
        core::mem::size_of::<embassy_executor::raw::TaskStorage<super::lifecycle::TaskFuture>>()
    );
}

#[test(task_path = crate)]
async fn configured_limit_and_parent_failure_roll_back() {
    let manager = alloc::boxed::Box::leak(alloc::boxed::Box::new(Manager::with_maximum_tasks(1)));
    let local = unsafe { embassy_executor::Spawner::for_current_executor().await };
    manager.register_spawner(local).unwrap();
    let root = manager.get_current_task_identifier().await;
    for parent in [root, TaskIdentifier::new(123)] {
        assert!(
            manager
                .spawn(parent, "limited", None, async |_| {})
                .await
                .is_err()
        );
    }
    assert_eq!(manager.get_task_count(), 1);
    assert!(manager.with(|inner| inner.slots.is_empty()));
    manager
        .1
        .lock(|spawners| assert_eq!(spawners.borrow()[0].1.tasks, 0));
}

#[test(task_path = crate)]
async fn foreign_executor_is_rejected_without_running_non_send_future() {
    let manager = initialize();
    let root = manager.get_current_task_identifier().await;
    let foreign = std::thread::spawn(move || {
        let executor = alloc::boxed::Box::leak(alloc::boxed::Box::new(
            embassy_executor::raw::Executor::new(core::ptr::null_mut()),
        ));
        manager.register_spawner(executor.spawner()).unwrap()
    })
    .join()
    .unwrap();
    let rc = alloc::rc::Rc::new(());
    let result = manager
        .spawn(root, "foreign", Some(foreign), move |_| async move {
            drop(rc);
        })
        .await;
    assert!(matches!(result, Err(Error::InvalidSpawnerIdentifier)));
    assert_eq!(manager.get_task_count(), 1);
    manager.unregister_spawner(foreign).unwrap();
}

#[test(task_path = crate)]
async fn spawner_failure_and_metadata_contention_do_not_leak_or_spin() {
    let manager = alloc::boxed::Box::leak(alloc::boxed::Box::new(Manager::new()));
    assert!(matches!(
        manager
            .spawn(Manager::ROOT_TASK_IDENTIFIER, "missing", None, async |_| {})
            .await,
        Err(Error::NoSpawnerAvailable)
    ));
    assert_eq!(manager.get_task_count(), 0);
    let local = unsafe { embassy_executor::Spawner::for_current_executor().await };
    // The spawner table has its own lock: the task table can be held.
    manager.with(|_| {
        let id = manager.register_spawner(local).unwrap();
        manager.unregister_spawner(id).unwrap();
    });
    manager.register_spawner(local).unwrap();
    let root = manager.get_current_task_identifier().await;
    assert!(matches!(
        manager
            .spawn(TaskIdentifier::new(123), "bad parent", None, async |_| {})
            .await,
        Err(Error::InvalidTaskIdentifier)
    ));
    assert_eq!(manager.get_task_count(), 1);
    manager
        .1
        .lock(|spawners| assert_eq!(spawners.borrow()[0].1.tasks, 0));
    manager.unregister(root).unwrap();
    assert_eq!(
        manager.try_get_current_task_identifier().await,
        Err(Error::ThreadNotRegistered)
    );
}

#[test(task_path = crate)]
async fn storage_grows_only_when_busy_and_respects_peak_limit() {
    let manager = alloc::boxed::Box::leak(alloc::boxed::Box::new(Manager::with_maximum_tasks(7)));
    let local = unsafe { embassy_executor::Spawner::for_current_executor().await };
    let spawner = manager.register_spawner(local).unwrap();
    let root = manager.get_current_task_identifier().await;
    let mut running = Vec::new();
    for index in 0..6 {
        let (release, wait) = JoinHandle::new();
        let (handle, id) = manager
            .spawn(
                root,
                "held",
                None,
                move |_| async move { wait.join().await },
            )
            .await
            .unwrap();
        manager.with(|inner| {
            assert_eq!(inner.slots.len(), (index / 2 + 1) * 2);
            // The child has not run yet, but its slot already identifies it.
            let internal = Manager::get_task(inner, id).unwrap().internal_identifier;
            assert_eq!(inner.find_internal(internal).unwrap().identifier, id);
        });
        running.push((release, handle));
    }
    assert!(matches!(
        manager.spawn(root, "overflow", None, async |_| {}).await,
        Err(Error::TooManyTasks)
    ));
    assert_eq!(manager.unregister_spawner(spawner), Err(Error::AlreadySet));
    for (release, handle) in running {
        release.signal(());
        handle.join().await;
    }
    assert_eq!(manager.get_task_count(), 1);
    assert_eq!(manager.with(|inner| inner.slots.len()), 6);
    manager.unregister_spawner(spawner).unwrap();
}

#[test(task_path = crate)]
async fn send_spawn_balances_executors_and_keeps_non_send_state_remote() {
    let manager = initialize();
    let root = manager.get_current_task_identifier().await;
    let local = manager.get_spawner(root).unwrap();
    let remote = crate::test_executor::new_thread_executor(manager).await;
    let caller = std::thread::current().id();
    // The idle remote registration is least loaded; the root occupies `local`.
    let (release, wait) = JoinHandle::<()>::new();
    let (held, held_id) = manager
        .spawn_send(root, "held", None, move |id| async move {
            // Rc makes this future !Send: it must be created and dropped remotely.
            let identity = alloc::rc::Rc::new(id);
            wait.join().await;
            assert_eq!(manager.get_current_task_identifier().await, *identity);
            (std::thread::current().id(), *identity)
        })
        .unwrap();
    assert_eq!(manager.get_spawner(held_id), Ok(remote));
    // Equal loads choose the lowest identifier, here the caller's executor.
    let (balanced, balanced_id) = manager
        .spawn_send(root, "balanced", None, |_| async {
            std::thread::current().id()
        })
        .unwrap();
    assert_eq!(manager.get_spawner(balanced_id), Ok(local));
    assert_eq!(balanced.join().await, caller);
    release.signal(());
    let (thread, observed) = held.join().await;
    assert_ne!(thread, caller);
    assert_eq!(observed, held_id);
    // Local and Send tasks share the same bounded storage.
    let before = manager.with(|inner| inner.slots.len()).max(4);
    for _ in 0..100 {
        let remote_task = manager
            .spawn_send(root, "remote", Some(remote), |_| async {})
            .unwrap();
        remote_task.0.join().await;
        manager
            .spawn(root, "local", None, async |_| {})
            .await
            .unwrap()
            .0
            .join()
            .await;
    }
    let slots = manager.with(|inner| inner.slots.len());
    assert!(
        slots <= before,
        "alternating executors grew storage to {slots}"
    );
    assert!(matches!(
        manager.spawn_send(root, "missing", Some(usize::MAX), |_| async {}),
        Err(Error::InvalidSpawnerIdentifier)
    ));
    assert_eq!(manager.get_task_count(), 1);
    manager.1.lock(|spawners| {
        let spawners = spawners.borrow();
        assert_eq!(spawners[local].1.tasks, 1);
        assert_eq!(spawners[remote].1.tasks, 0);
    });
}

#[test(task_path = crate)]
async fn explicit_send_spawn_stays_on_the_selected_executor() {
    let manager = initialize();
    let root = manager.get_current_task_identifier().await;
    let primary = manager.get_spawner(root).unwrap();
    let caller = std::thread::current().id();

    let (handle, _) = manager
        .spawn_on_executor(root, "primary", primary, |_| async {
            std::thread::current().id()
        })
        .unwrap();
    assert_eq!(handle.join().await, caller);

    let secondary = crate::test_executor::new_thread_executor(manager).await;
    let (handle, _) = manager
        .spawn_on_executor(root, "secondary", secondary, move |task| async move {
            let first_poll = std::thread::current().id();
            crate::yield_now().await;
            assert_eq!(first_poll, std::thread::current().id());
            assert_eq!(manager.get_spawner(task), Ok(secondary));
            first_poll
        })
        .unwrap();
    assert_ne!(handle.join().await, caller);
}

#[test(task_path = crate)]
async fn static_slots_back_every_task_storage_header() {
    static SLOTS: [TaskSlot; 2] = [const { TaskSlot::new() }; 2];
    static MANAGER: Manager = Manager::with_static_slots(&SLOTS);
    let local = unsafe { embassy_executor::Spawner::for_current_executor().await };
    MANAGER.register_spawner(local).unwrap();
    let root = MANAGER.get_current_task_identifier().await;
    let (release, wait) = JoinHandle::new();
    let (handle, identifier) = MANAGER
        .spawn(
            root,
            "held",
            None,
            move |_| async move { wait.join().await },
        )
        .await
        .unwrap();
    MANAGER.with(|inner| {
        assert_eq!(
            Manager::get_task(inner, identifier)
                .unwrap()
                .internal_identifier,
            &raw const SLOTS[0].0 as usize
        );
        assert!(core::ptr::eq(inner.slots[1], &SLOTS[1].0));
    });
    release.signal(());
    handle.join().await;
}

#[cfg(not(feature = "metrics"))]
#[test(task_path = crate)]
async fn metrics_are_unavailable_without_the_feature() {
    const { assert!(!crate::metrics::ENABLED) };
    assert_eq!(
        core::mem::size_of::<crate::metrics::RuntimeMemoryGuard<'_>>(),
        0
    );
    let manager = initialize();
    for memory in [
        crate::metrics::RuntimeMemory::native_stack(4096),
        crate::metrics::RuntimeMemory::webassembly_linear_memory(65_536),
    ] {
        let _guard = manager.report_runtime_memory(TaskIdentifier::new(0), memory);
    }
    manager.with(|_| {
        assert_eq!(
            manager.sample_metrics(&mut [], &mut []),
            Err(crate::metrics::MetricsError::Unavailable)
        );
    });
}

#[cfg(feature = "metrics")]
struct TestMetrics {
    timestamp_nanoseconds: u64,
    tasks: Vec<TaskMetrics>,
    executors: Vec<ExecutorMetrics>,
}

#[cfg(feature = "metrics")]
fn sample_metrics(manager: &Manager) -> TestMetrics {
    let mut tasks = [TaskMetrics::default(); 4];
    let mut executors = [ExecutorMetricsSlot::default(); 2];
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    let sample = loop {
        match manager.sample_metrics(&mut executors, &mut tasks) {
            Ok(sample) => break sample,
            Err(MetricsError::Busy) if std::time::Instant::now() < deadline => {
                std::thread::yield_now();
            }
            Err(error) => panic!("sampling failed: {error:?}"),
        }
    };
    TestMetrics {
        timestamp_nanoseconds: sample.timestamp_nanoseconds,
        tasks: tasks[..sample.task_count].into(),
        executors: executors[..sample.executor_count]
            .iter()
            .map(|slot| *slot.metrics().unwrap())
            .collect(),
    }
}

#[cfg(feature = "metrics")]
#[test(task_path = crate)]
async fn metrics_sample_only_the_prefix_without_allocating() {
    let manager = initialize();
    let root = manager.get_current_task_identifier().await;
    let (worker, _) = manager
        .spawn(
            root,
            "a task with a heap-allocated name",
            None,
            async |_| {},
        )
        .await
        .unwrap();

    let mut tasks = [TaskMetrics::default(); 1];
    let mut executors = [ExecutorMetricsSlot::default(); 2];
    // A failed sample can write records, so it has its own slices.
    let mut busy_tasks = [TaskMetrics::default(); 1];
    let mut busy_executors = [ExecutorMetricsSlot::default(); 2];
    let before_counts = CountingAllocator::counts();
    let sample = manager.sample_metrics(&mut executors, &mut tasks);
    let count_only = manager.sample_metrics(&mut [], &mut []);
    // A caller inside the critical section gets `Busy`, not a panic, and the
    // failure does not allocate.
    let busy = manager.with(|_| manager.sample_metrics(&mut busy_executors, &mut busy_tasks));
    let accounting = CountingAllocator::counts().since(before_counts);
    assert_eq!(busy, Err(MetricsError::Busy));
    let sample = sample.unwrap();
    let count_only = count_only.unwrap();
    assert_eq!(accounting, (0, 0));
    assert_eq!(sample.task_count, 2);
    assert_eq!(sample.executor_count, 1);
    assert_eq!(count_only.task_count, 2);
    assert_eq!(count_only.executor_count, 1);
    assert_eq!(tasks[0].identifier, root);
    assert!(executors[0].metrics().is_some());
    assert!(executors[1].metrics().is_none());
    assert!(count_only.timestamp_nanoseconds >= sample.timestamp_nanoseconds);
    worker.join().await;
}

#[cfg(feature = "metrics")]
#[std::prelude::v1::test]
fn executor_samples_follow_the_lowest_live_registration() {
    use embassy_executor::raw::Executor;

    static MANAGER: Manager = Manager::new();
    let executor =
        alloc::boxed::Box::leak(alloc::boxed::Box::new(Executor::new(core::ptr::null_mut())));
    let other =
        alloc::boxed::Box::leak(alloc::boxed::Box::new(Executor::new(core::ptr::null_mut())));
    let mut slots = [ExecutorMetricsSlot::default(); 1];
    let first = MANAGER.register_spawner(executor.spawner()).unwrap();
    let second = MANAGER.register_spawner(other.spawner()).unwrap();
    let duplicate = MANAGER.register_spawner(executor.spawner()).unwrap();

    let sample = |slots: &mut [ExecutorMetricsSlot]| {
        assert_eq!(
            MANAGER
                .sample_metrics(slots, &mut [])
                .unwrap()
                .executor_count,
            2
        );
        *slots[0].metrics().unwrap()
    };
    assert_eq!(sample(&mut slots).spawner, first);
    MANAGER.unregister_spawner(first).unwrap();
    assert_eq!(sample(&mut slots).spawner, second);
    let mut full = [ExecutorMetricsSlot::default(); 2];
    sample(&mut full);
    assert_eq!(full[1].metrics().unwrap().spawner, duplicate);

    let reused = MANAGER.register_spawner(executor.spawner()).unwrap();
    assert_eq!(reused, first);
    assert_eq!(sample(&mut slots).spawner, reused);
    MANAGER.unregister_spawner(duplicate).unwrap();
    assert_eq!(sample(&mut slots).spawner, reused);
}

#[cfg(all(feature = "metrics", panic = "unwind", not(target_arch = "wasm32")))]
#[std::prelude::v1::test]
fn panicking_poll_stops_executor_busy_time() {
    use alloc::boxed::Box;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    let manager: &'static Manager = Box::leak(Box::new(Manager::new()));
    let panic = catch_unwind(AssertUnwindSafe(|| {
        let executor = Box::leak(Box::new(embassy_executor::Executor::new()));
        executor.run_until(
            |spawner| {
                manager.register_spawner(spawner).unwrap();
                manager
                    .spawn_on(
                        spawner,
                        Manager::ROOT_TASK_IDENTIFIER,
                        "panicking task",
                        None,
                        |_| async { std::panic::panic_any(42_u32) },
                    )
                    .unwrap();
            },
            || true,
        );
    }))
    .unwrap_err();
    assert_eq!(panic.downcast_ref::<u32>(), Some(&42));

    let sample = || sample_metrics(manager).executors[0];
    let first = sample();
    let mut later = sample();
    while later.timestamp_nanoseconds == first.timestamp_nanoseconds {
        later = sample();
    }
    assert_eq!(later.busy_nanoseconds, first.busy_nanoseconds);
    assert_eq!(later.polls, 1);
}

/// Busy-wait so the poll takes measurable time on the test clock.
#[cfg(feature = "metrics")]
fn spin(duration: Duration) {
    let start = std::time::Instant::now();
    while start.elapsed() < duration {
        core::hint::spin_loop();
    }
}

#[cfg(feature = "metrics")]
#[test(task_path = crate)]
async fn metrics_count_task_polls_and_executor_load() {
    let manager = initialize();
    let root = manager.get_current_task_identifier().await;
    let first = sample_metrics(manager);
    let release: &'static embassy_sync::signal::Signal<
        embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex,
        (),
    > = alloc::boxed::Box::leak(alloc::boxed::Box::new(embassy_sync::signal::Signal::new()));
    let (worker, worker_identifier) = manager
        .spawn(root, "metrics worker", None, async move |_| {
            for _ in 0..3 {
                spin(Duration::from_millis(2));
                crate::yield_now().await;
            }
            release.wait().await;
        })
        .await
        .unwrap();
    // Let the worker run its three busy polls and park on the signal.
    for _ in 0..10 {
        crate::yield_now().await;
    }
    // A sleeping executor accumulates idle time through the test executor's hook.
    crate::sleep(Duration::from_millis(5)).await;
    let second = sample_metrics(manager);
    let task = second
        .tasks
        .iter()
        .find(|task| task.identifier == worker_identifier)
        .unwrap();
    assert!(task.polls >= 4, "{task:?}");
    // Measured durations may fall one clock tick short of the real ones.
    assert!(task.busy_nanoseconds >= 5_900_000, "{task:?}");
    assert!(task.longest_poll_nanoseconds >= 1_900_000, "{task:?}");
    assert!(task.longest_poll_nanoseconds <= task.busy_nanoseconds);
    let spawner = manager.get_spawner(root).unwrap();
    assert_eq!(task.spawner, spawner);
    let executor = unsafe { embassy_executor::Spawner::for_current_executor().await }.executor_id();
    assert_eq!(task.executor, Some(executor));

    let before = first
        .executors
        .iter()
        .find(|executor| executor.spawner == spawner)
        .unwrap();
    let after = second
        .executors
        .iter()
        .find(|executor| executor.spawner == spawner)
        .unwrap();
    assert_eq!(before.executor, after.executor);
    assert!(second.timestamp_nanoseconds > first.timestamp_nanoseconds);
    assert!(after.polls >= before.polls + 4);
    let busy = after.busy_nanoseconds - before.busy_nanoseconds;
    let idle = after.idle_nanoseconds.unwrap() - before.idle_nanoseconds.unwrap();
    let elapsed = after.timestamp_nanoseconds - before.timestamp_nanoseconds;
    assert!(after.timestamp_nanoseconds <= second.timestamp_nanoseconds);
    assert!(busy >= 5_900_000, "busy {busy}");
    // A runnable but descheduled thread records no idle time, so under load
    // the sleep can measure far less than 5 ms of idle time.
    assert!(idle > 0, "idle {idle}");
    // Same thread, nanosecond clock: no rounding or cross-core excess.
    assert!(busy + idle <= elapsed, "{busy} + {idle} > {elapsed}");

    release.signal(());
    worker.join().await;
    let third = sample_metrics(manager);
    assert!(
        !third
            .tasks
            .iter()
            .any(|task| task.identifier == worker_identifier)
    );
    let last = third
        .executors
        .iter()
        .find(|executor| executor.spawner == spawner)
        .unwrap();
    // Executor counters keep the time of finished tasks.
    assert!(last.busy_nanoseconds >= after.busy_nanoseconds);
    assert!(last.polls > after.polls);
}

#[cfg(feature = "metrics")]
#[test(task_path = crate)]
async fn reused_slots_restart_task_counters() {
    let manager = initialize();
    let root = manager.get_current_task_identifier().await;
    let mut generations = Vec::new();
    for _ in 0..2 {
        let (gate, identifier) = manager
            .spawn(root, "reused metrics", None, async |_| {
                crate::yield_now().await;
            })
            .await
            .unwrap();
        let snapshot = sample_metrics(manager);
        let task = snapshot
            .tasks
            .iter()
            .find(|task| task.identifier == identifier)
            .unwrap();
        // Not polled yet: the previous task's counters were reset on claim.
        assert_eq!(task.polls, 0);
        assert_eq!(task.busy_nanoseconds, 0);
        generations.push(task.generation);
        gate.join().await;
    }
    assert_ne!(generations[0], generations[1]);
}

#[cfg(feature = "metrics")]
#[test(task_path = crate)]
async fn executors_on_other_threads_are_reported_separately() {
    let manager = initialize();
    let root = manager.get_current_task_identifier().await;
    let local = manager.get_spawner(root).unwrap();
    let remote = crate::test_executor::new_thread_executor(manager).await;
    let (handle, identifier) = manager
        .spawn_send(root, "remote metrics", Some(remote), |_| async {
            spin(Duration::from_millis(3));
        })
        .unwrap();
    handle.join().await;
    let snapshot = sample_metrics(manager);
    assert!(
        !snapshot
            .tasks
            .iter()
            .any(|task| task.identifier == identifier)
    );
    let local = snapshot
        .executors
        .iter()
        .find(|executor| executor.spawner == local)
        .unwrap();
    let remote = snapshot
        .executors
        .iter()
        .find(|executor| executor.spawner == remote)
        .unwrap();
    assert_ne!(local.executor, remote.executor);
    assert!(remote.busy_nanoseconds >= 2_900_000, "{remote:?}");
    // The remote executor created its idle hook before registering.
    assert!(remote.idle_nanoseconds.is_some(), "{remote:?}");
}

#[cfg(feature = "metrics")]
#[test(task_path = crate)]
async fn executors_sampled_while_another_thread_writes_never_decrease() {
    use portable_atomic::{AtomicBool, Ordering};
    let manager = initialize();
    let root = manager.get_current_task_identifier().await;
    let remote = crate::test_executor::new_thread_executor(manager).await;
    let stop: &'static AtomicBool =
        alloc::boxed::Box::leak(alloc::boxed::Box::new(AtomicBool::new(false)));
    // The remote executor alternates short busy polls and short waits.
    let (handle, _) = manager
        .spawn_send(root, "metrics load", Some(remote), move |_| async move {
            while !stop.load(Ordering::Relaxed) {
                spin(Duration::from_micros(50));
                crate::sleep(Duration::from_micros(50)).await;
            }
        })
        .unwrap();
    let executor_of = |snapshot: &TestMetrics| {
        *snapshot
            .executors
            .iter()
            .find(|executor| executor.spawner == remote)
            .unwrap()
    };
    let mut previous = executor_of(&sample_metrics(manager));
    // Keep sampling until the remote executor alternated polls and waits
    // many times, even when both threads share one processor.
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let mut samples = 0;
    while samples < 2_000 || previous.polls < 50 {
        assert!(std::time::Instant::now() < deadline, "{previous:?}");
        samples += 1;
        let current = executor_of(&sample_metrics(manager));
        assert_eq!(current.executor, previous.executor);
        assert!(current.timestamp_nanoseconds >= previous.timestamp_nanoseconds);
        assert!(current.polls >= previous.polls);
        assert!(
            current.busy_nanoseconds >= previous.busy_nanoseconds,
            "{previous:?} {current:?}"
        );
        let (previous_idle, current_idle) = (
            previous.idle_nanoseconds.unwrap_or(0),
            current.idle_nanoseconds.unwrap_or(0),
        );
        assert!(current_idle >= previous_idle, "{previous:?} {current:?}");
        // Per-executor timestamps bound the accounted time exactly on x86
        // with a nanosecond clock. Weakly ordered hosts can extrapolate a
        // period in progress by up to the writer's store latency.
        let tolerance = if cfg!(target_arch = "x86_64") {
            0
        } else {
            10_000
        };
        let accounted =
            (current.busy_nanoseconds - previous.busy_nanoseconds) + (current_idle - previous_idle);
        assert!(
            accounted <= current.timestamp_nanoseconds - previous.timestamp_nanoseconds + tolerance,
            "{previous:?} {current:?}"
        );
        previous = current;
    }
    stop.store(true, Ordering::Relaxed);
    handle.join().await;
    assert!(previous.busy_nanoseconds > 0, "{previous:?}");
    assert!(previous.idle_nanoseconds.unwrap_or(0) > 0, "{previous:?}");
}

#[cfg(feature = "metrics")]
#[test(task_path = crate)]
async fn runtime_memory_reports_kind_and_restores_by_generation() {
    let manager = initialize();
    let root = manager.get_current_task_identifier().await;
    let runtime_memory_of = |task: TaskIdentifier| {
        sample_metrics(manager)
            .tasks
            .into_iter()
            .find(|record| record.identifier == task)
            .unwrap()
            .runtime_memory
    };

    assert_eq!(runtime_memory_of(root), None);
    let before_counts = CountingAllocator::counts();
    let native = manager.report_runtime_memory(root, RuntimeMemory::native_stack(8192));
    let accounting = CountingAllocator::counts().since(before_counts);
    assert_eq!(accounting, (0, 0));
    assert_eq!(
        runtime_memory_of(root),
        Some(RuntimeMemory::native_stack(8192))
    );

    let guest =
        manager.report_runtime_memory(root, RuntimeMemory::webassembly_linear_memory(65_536));
    assert_eq!(
        runtime_memory_of(root),
        Some(RuntimeMemory::webassembly_linear_memory(65_536))
    );
    drop(guest);
    assert_eq!(
        runtime_memory_of(root),
        Some(RuntimeMemory::native_stack(8192))
    );
    drop(native);
    assert_eq!(runtime_memory_of(root), None);

    let (first_handle, first) = manager
        .spawn(root, "first", None, async |_| {})
        .await
        .unwrap();
    let stale_guard = manager.report_runtime_memory(first, RuntimeMemory::native_stack(4096));
    assert_eq!(
        runtime_memory_of(first),
        Some(RuntimeMemory::native_stack(4096))
    );
    first_handle.join().await;

    let (second_handle, second) = manager
        .spawn(root, "second", None, async |_| {})
        .await
        .unwrap();
    assert_eq!(first, second);
    let current_guard =
        manager.report_runtime_memory(second, RuntimeMemory::webassembly_linear_memory(131_072));
    drop(stale_guard);
    assert_eq!(
        runtime_memory_of(second),
        Some(RuntimeMemory::webassembly_linear_memory(131_072))
    );
    drop(current_guard);
    assert_eq!(runtime_memory_of(second), None);
    second_handle.join().await;
}

#[cfg_attr(miri, ignore = "the timer queue of Embassy, see core#1726")]
#[test(task_path = crate)]
async fn send_signal_wakes_task_waiting_without_deadline() {
    use portable_atomic::{AtomicBool, Ordering};
    let manager = initialize();
    let root = manager.get_current_task_identifier().await;
    let spawner = manager.get_spawner(root).unwrap();
    let waiting: &'static AtomicBool =
        alloc::boxed::Box::leak(alloc::boxed::Box::new(AtomicBool::new(false)));

    let (handle, child) = manager
        .spawn(
            root,
            "Signal waiter",
            Some(spawner),
            move |task| async move {
                waiting.store(true, Ordering::Release);
                loop {
                    if get_instance().peek_signal(task).unwrap().is_some() {
                        break;
                    }
                    crate::wait_for_wake(None).await;
                }
                assert_eq!(
                    get_instance().pop_signal(task).unwrap(),
                    Some(Signal::Termination)
                );
            },
        )
        .await
        .unwrap();

    while !waiting.load(Ordering::Acquire) {
        crate::yield_now().await;
    }
    // Let the child reach `wait_for_wake(None)` before sending the signal.
    Manager::sleep(Duration::from_millis(5)).await;
    get_instance()
        .send_signal(child, Signal::Termination)
        .unwrap();
    handle.join().await;
}

#[test(task_path = crate)]
async fn terminating_signals_are_visible_with_other_signals_pending() {
    let manager = initialize();
    let task = manager.get_current_task_identifier().await;
    manager.send_signal(task, Signal::Hangup).unwrap();
    assert!(!manager.termination_requested(task));
    manager.send_signal(task, Signal::Kill).unwrap();
    assert!(manager.termination_requested(task));
    assert_eq!(manager.peek_signal(task), Ok(Some(Signal::Hangup)));
}

#[cfg(feature = "process_control")]
#[test(task_path = crate)]
async fn checked_signals_require_root_or_the_current_owner() {
    let manager = initialize();
    let caller = manager.get_current_task_identifier().await;
    let owner = UserIdentifier::new(1);
    let target = manager.register(caller, "Target").unwrap();
    let handle = manager.authority(target).unwrap();
    manager.set_user(target, owner).unwrap();

    manager.set_user(caller, UserIdentifier::new(2)).unwrap();
    assert_eq!(
        handle.send_signal(Signal::Termination).await,
        Err(Error::OperationNotPermitted)
    );
    assert_eq!(manager.peek_signal(target), Ok(None));

    manager.set_user(caller, owner).unwrap();
    handle.send_signal(Signal::Termination).await.unwrap();
    assert_eq!(manager.pop_signal(target), Ok(Some(Signal::Termination)));

    manager.set_user(caller, UserIdentifier::ROOT).unwrap();
    handle.send_signal(Signal::Kill).await.unwrap();
    assert_eq!(manager.pop_signal(target), Ok(Some(Signal::Kill)));
}

#[cfg(feature = "process_control")]
#[test(task_path = crate)]
async fn a_checked_signal_cannot_reach_a_reused_identifier() {
    let manager = initialize();
    let root = manager.get_current_task_identifier().await;
    let target = manager.register(root, "Original").unwrap();
    let first = manager.next_task(None).unwrap();
    assert_eq!(first.identifier(), root);
    let handle = manager.next_task(Some(root)).unwrap();
    assert_eq!(handle.identifier(), target);
    assert_eq!(handle.owner_and_name().unwrap().1, "Original");
    assert!(manager.next_task(Some(target)).is_none());

    drop(manager.unregister(target).unwrap());
    assert_eq!(manager.register(root, "Replacement").unwrap(), target);

    assert_eq!(
        handle.send_signal(Signal::Kill).await,
        Err(Error::InvalidTaskIdentifier)
    );
    assert_eq!(handle.owner_and_name(), Err(Error::InvalidTaskIdentifier));
    assert_eq!(manager.peek_signal(target), Ok(None));
}

#[cfg(feature = "terminal_interrupt")]
#[test(task_path = crate)]
async fn terminal_checks_the_owner_and_rejects_reuse() {
    let manager = initialize();
    let caller = manager.get_current_task_identifier().await;
    let target = manager.register(caller, "Command").unwrap();
    let generation = manager.authority(target).unwrap().generation();
    let select = || {
        core::future::poll_fn(|context| {
            core::task::Poll::Ready(manager.foreground_task(context, generation))
        })
    };
    manager.set_user(caller, UserIdentifier::new(1)).unwrap();
    assert!(matches!(select().await, Err(Error::OperationNotPermitted)));
    manager.set_user(target, UserIdentifier::new(1)).unwrap();
    let foreground = select().await.unwrap();
    foreground.interrupt().unwrap();
    assert_eq!(manager.pop_signal(target), Ok(Some(Signal::Interrupt)));
    manager.set_user(target, UserIdentifier::ROOT).unwrap();
    assert_eq!(foreground.interrupt(), Err(Error::OperationNotPermitted));
    manager.set_user(caller, UserIdentifier::ROOT).unwrap();
    drop(manager.unregister(target).unwrap());
    assert_eq!(manager.register(caller, "Replacement").unwrap(), target);
    assert_eq!(foreground.interrupt(), Err(Error::InvalidTaskIdentifier));
    assert!(matches!(select().await, Err(Error::InvalidTaskIdentifier)));
    assert_eq!(manager.peek_signal(target), Ok(None));
}

#[cfg(feature = "terminal_interrupt")]
#[test(task_path = crate)]
async fn only_the_foreground_pipeline_stops_without_reading_input() {
    let manager = initialize();
    let shell = manager.get_current_task_identifier().await;
    let generation = manager.authority(shell).unwrap().generation();
    let foreground = core::future::poll_fn(|context| {
        core::task::Poll::Ready(manager.foreground_task(context, generation))
    })
    .await
    .unwrap();
    manager.set_user(shell, UserIdentifier::new(1)).unwrap();
    let background = manager.register(shell, "Background").unwrap();
    let (stage, _) = manager
        .spawn(shell, "Stage", None, move |stage| async move {
            manager.follow_parent_interrupts().await.unwrap();
            let (command, _) = manager
                .spawn(stage, "Command", None, move |command| async move {
                    manager
                        .grant_identity(command, UserIdentifier::ROOT, GroupIdentifier::ROOT)
                        .unwrap();
                    manager.follow_parent_interrupts().await.unwrap();
                    core::future::poll_fn(|_| {
                        if manager.termination_requested(command) {
                            core::task::Poll::Ready(())
                        } else {
                            core::task::Poll::Pending
                        }
                    })
                    .await;
                })
                .await
                .unwrap();
            command.join().await;
            assert!(manager.take_interrupt(stage).unwrap());
        })
        .await
        .unwrap();
    yield_now().await;
    yield_now().await;
    manager.send_signal(shell, Signal::Termination).unwrap();
    foreground.interrupt().unwrap();
    use embassy_futures::select::{Either, select};
    assert!(matches!(
        select(stage.join(), Manager::sleep(Duration::from_secs(1))).await,
        Either::First(())
    ));
    assert!(manager.take_interrupt(shell).unwrap());
    assert_eq!(manager.peek_signal(shell), Ok(Some(Signal::Termination)));
    assert_eq!(manager.peek_signal(background), Ok(None));
}
