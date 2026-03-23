#include <gtest/gtest.h>
#include "kepler/physics/collision.hpp"

using namespace kepler::physics;
using namespace kepler;

TEST(CollisionSystem, RaycastReturnsNulloptStub) {
    CollisionSystem sys;
    auto hit = sys.raycast(0, 0, 0, 0, -1, 0);
    EXPECT_FALSE(hit.has_value());
}

TEST(CollisionSystem, AddContact) {
    CollisionSystem sys;
    ContactPoint cp;
    cp.body_a = UUID::generate();
    cp.body_b = UUID::generate();
    cp.penetration_depth = 0.1f;

    sys.add_contact(cp);
    EXPECT_EQ(sys.contact_count(), 1u);
}

TEST(CollisionSystem, ClearContacts) {
    CollisionSystem sys;
    ContactPoint cp;
    cp.body_a = UUID::generate();
    cp.body_b = UUID::generate();

    sys.add_contact(cp);
    sys.add_contact(cp);
    EXPECT_EQ(sys.contact_count(), 2u);

    sys.clear_contacts();
    EXPECT_EQ(sys.contact_count(), 0u);
}

TEST(CollisionSystem, GetContacts) {
    CollisionSystem sys;
    ContactPoint cp;
    cp.body_a = UUID::generate();
    cp.body_b = UUID::generate();
    cp.point_x = 1.0f;
    cp.point_y = 2.0f;
    cp.point_z = 3.0f;

    sys.add_contact(cp);
    const auto& contacts = sys.get_contacts();
    ASSERT_EQ(contacts.size(), 1u);
    EXPECT_FLOAT_EQ(contacts[0].point_x, 1.0f);
    EXPECT_FLOAT_EQ(contacts[0].point_y, 2.0f);
    EXPECT_FLOAT_EQ(contacts[0].point_z, 3.0f);
}
