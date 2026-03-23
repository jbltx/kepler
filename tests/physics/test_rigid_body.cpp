#include <gtest/gtest.h>
#include "kepler/physics/rigid_body.hpp"

using namespace kepler::physics;
using namespace kepler;

TEST(RigidBodyManager, AddBody) {
    RigidBodyManager mgr;
    RigidBodyDesc desc;
    desc.mass = 5.0f;
    desc.friction = 0.8f;

    UUID id = mgr.add_body(desc);
    EXPECT_FALSE(id.is_nil());
    EXPECT_EQ(mgr.body_count(), 1u);
}

TEST(RigidBodyManager, RemoveBody) {
    RigidBodyManager mgr;
    RigidBodyDesc desc;
    UUID id = mgr.add_body(desc);
    EXPECT_TRUE(mgr.remove_body(id));
    EXPECT_EQ(mgr.body_count(), 0u);
}

TEST(RigidBodyManager, RemoveNonExistentReturnsFalse) {
    RigidBodyManager mgr;
    UUID fake = UUID::generate();
    EXPECT_FALSE(mgr.remove_body(fake));
}

TEST(RigidBodyManager, GetBody) {
    RigidBodyManager mgr;
    RigidBodyDesc desc;
    desc.mass = 3.0f;
    desc.body_type = BodyType::Static;

    UUID id = mgr.add_body(desc);
    auto result = mgr.get_body(id);
    ASSERT_TRUE(result.has_value());
    EXPECT_FLOAT_EQ(result->mass, 3.0f);
    EXPECT_EQ(result->body_type, BodyType::Static);
}

TEST(RigidBodyManager, GetNonExistentReturnsNullopt) {
    RigidBodyManager mgr;
    UUID fake = UUID::generate();
    EXPECT_FALSE(mgr.get_body(fake).has_value());
}

TEST(RigidBodyManager, SetAndGetVelocity) {
    RigidBodyManager mgr;
    RigidBodyDesc desc;
    UUID id = mgr.add_body(desc);

    mgr.set_velocity(id, 1.0f, 2.0f, 3.0f);
    auto vel = mgr.get_velocity(id);
    EXPECT_FLOAT_EQ(vel.x, 1.0f);
    EXPECT_FLOAT_EQ(vel.y, 2.0f);
    EXPECT_FLOAT_EQ(vel.z, 3.0f);
}

TEST(RigidBodyManager, ApplyForceDoesNotCrash) {
    RigidBodyManager mgr;
    RigidBodyDesc desc;
    UUID id = mgr.add_body(desc);
    EXPECT_NO_THROW(mgr.apply_force(id, 10.0f, 0.0f, 0.0f));
}

TEST(RigidBodyManager, MultipleBodyManagement) {
    RigidBodyManager mgr;
    for (int i = 0; i < 10; ++i) {
        RigidBodyDesc desc;
        desc.mass = static_cast<f32>(i + 1);
        mgr.add_body(desc);
    }
    EXPECT_EQ(mgr.body_count(), 10u);
}
