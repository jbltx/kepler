#pragma once

#include "kepler/core/types.hpp"
#include "kepler/core/uuid.hpp"
#include "kepler/core/log.hpp"

#include <optional>
#include <vector>

namespace kepler::physics {

/// Result of a raycast query.
struct RaycastHit {
    UUID body_id;
    f32 point_x = 0.0f;
    f32 point_y = 0.0f;
    f32 point_z = 0.0f;
    f32 normal_x = 0.0f;
    f32 normal_y = 1.0f;
    f32 normal_z = 0.0f;
    f32 distance = 0.0f;
};

/// A contact point between two bodies.
struct ContactPoint {
    UUID body_a;
    UUID body_b;
    f32 point_x = 0.0f;
    f32 point_y = 0.0f;
    f32 point_z = 0.0f;
    f32 normal_x = 0.0f;
    f32 normal_y = 0.0f;
    f32 normal_z = 0.0f;
    f32 penetration_depth = 0.0f;
};

/// Collision detection system stub (Jolt-style).
class CollisionSystem {
public:
    /// Perform a raycast (stub — always returns nullopt).
    [[nodiscard]] std::optional<RaycastHit> raycast(
        f32 origin_x, f32 origin_y, f32 origin_z,
        f32 dir_x, f32 dir_y, f32 dir_z,
        f32 max_distance = 1000.0f) const;

    /// Get all current contact points.
    [[nodiscard]] const std::vector<ContactPoint>& get_contacts() const { return contacts_; }

    /// Add a contact point (for testing / manual insertion).
    void add_contact(const ContactPoint& contact);

    /// Clear all contacts.
    void clear_contacts();

    /// Get the number of contact points.
    [[nodiscard]] std::size_t contact_count() const { return contacts_.size(); }

private:
    std::vector<ContactPoint> contacts_;
};

} // namespace kepler::physics
