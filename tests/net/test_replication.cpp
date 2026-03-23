#include <gtest/gtest.h>
#include "kepler/net/replication.hpp"

using namespace kepler;
using namespace kepler::net;

TEST(ReplicationManager, RegisterAndQuery) {
    ReplicationManager mgr;
    auto id = UUID::generate();

    ReplicationConfig cfg;
    cfg.entity_id = id;
    cfg.priority = ReplicationPriority::High;
    cfg.update_frequency = 30.0f;

    mgr.register_entity(cfg);

    EXPECT_TRUE(mgr.is_replicated(id));
    EXPECT_EQ(mgr.entity_count(), 1u);

    auto config = mgr.get_config(id);
    ASSERT_TRUE(config.has_value());
    EXPECT_EQ(config->priority, ReplicationPriority::High);
    EXPECT_FLOAT_EQ(config->update_frequency, 30.0f);
}

TEST(ReplicationManager, UnregisterRemovesEntity) {
    ReplicationManager mgr;
    auto id = UUID::generate();

    ReplicationConfig cfg;
    cfg.entity_id = id;
    mgr.register_entity(cfg);
    EXPECT_TRUE(mgr.is_replicated(id));

    mgr.unregister_entity(id);
    EXPECT_FALSE(mgr.is_replicated(id));
    EXPECT_EQ(mgr.entity_count(), 0u);
}

TEST(ReplicationManager, ReplicatedEntitiesReturnsAll) {
    ReplicationManager mgr;
    auto id1 = UUID::generate();
    auto id2 = UUID::generate();

    ReplicationConfig c1; c1.entity_id = id1;
    ReplicationConfig c2; c2.entity_id = id2;
    mgr.register_entity(c1);
    mgr.register_entity(c2);

    auto entities = mgr.replicated_entities();
    EXPECT_EQ(entities.size(), 2u);
}

TEST(ReplicationManager, EntitiesDueForUpdateRespectsFrequency) {
    ReplicationManager mgr;
    auto id = UUID::generate();

    ReplicationConfig cfg;
    cfg.entity_id = id;
    cfg.update_frequency = 10.0f; // interval = 0.1s

    mgr.register_entity(cfg);

    // At time 0, first call should return the entity (last_update = 0)
    auto due = mgr.entities_due_for_update(0.1f);
    EXPECT_EQ(due.size(), 1u);

    // Immediately after, shouldn't be due yet
    auto not_due = mgr.entities_due_for_update(0.15f);
    EXPECT_EQ(not_due.size(), 0u);

    // After enough time passes, should be due again
    auto due_again = mgr.entities_due_for_update(0.25f);
    EXPECT_EQ(due_again.size(), 1u);
}

TEST(ReplicationManager, NonExistentEntityNotReplicated) {
    ReplicationManager mgr;
    auto id = UUID::generate();
    EXPECT_FALSE(mgr.is_replicated(id));
    EXPECT_FALSE(mgr.get_config(id).has_value());
}
