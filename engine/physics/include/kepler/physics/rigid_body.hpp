#pragma once

#include "kepler/core/types.hpp"
#include "kepler/core/uuid.hpp"
#include "kepler/core/log.hpp"

#include <optional>
#include <string>
#include <unordered_map>
#include <vector>

namespace kepler::physics {

/// Type of rigid body.
enum class BodyType : u8 {
    Static,
    Kinematic,
    Dynamic
};

/// Collision shape type.
enum class ShapeType : u8 {
    Box,
    Sphere,
    Capsule,
    Mesh,
    ConvexHull
};

/// Descriptor for a collision shape.
struct ShapeDesc {
    ShapeType type = ShapeType::Box;
    f32 half_extent_x = 0.5f;
    f32 half_extent_y = 0.5f;
    f32 half_extent_z = 0.5f;
    f32 radius = 0.5f;
    f32 height = 1.0f;
};

/// Descriptor for creating a rigid body.
struct RigidBodyDesc {
    UUID entity_id;
    BodyType body_type = BodyType::Dynamic;
    ShapeDesc shape;
    f32 mass = 1.0f;
    f32 friction = 0.5f;
    f32 restitution = 0.3f;
    f32 position_x = 0.0f;
    f32 position_y = 0.0f;
    f32 position_z = 0.0f;
};

/// Velocity data for a rigid body.
struct BodyVelocity {
    f32 x = 0.0f;
    f32 y = 0.0f;
    f32 z = 0.0f;
};

/// Manages rigid bodies in the physics simulation (Jolt-style stub).
class RigidBodyManager {
public:
    /// Add a rigid body and return its UUID.
    UUID add_body(const RigidBodyDesc& desc);

    /// Remove a rigid body by its entity UUID.
    bool remove_body(const UUID& body_id);

    /// Get a rigid body descriptor by UUID.
    [[nodiscard]] std::optional<RigidBodyDesc> get_body(const UUID& body_id) const;

    /// Set linear velocity of a body.
    void set_velocity(const UUID& body_id, f32 vx, f32 vy, f32 vz);

    /// Get linear velocity of a body.
    [[nodiscard]] BodyVelocity get_velocity(const UUID& body_id) const;

    /// Apply a force to a body.
    void apply_force(const UUID& body_id, f32 fx, f32 fy, f32 fz);

    /// Get the number of registered bodies.
    [[nodiscard]] std::size_t body_count() const { return bodies_.size(); }

private:
    std::unordered_map<UUID, RigidBodyDesc> bodies_;
    std::unordered_map<UUID, BodyVelocity> velocities_;
};

} // namespace kepler::physics
