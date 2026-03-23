#include "kepler/physics/rigid_body.hpp"

namespace kepler::physics {

UUID RigidBodyManager::add_body(const RigidBodyDesc& desc) {
    UUID id = desc.entity_id.is_nil() ? UUID::generate() : desc.entity_id;
    bodies_[id] = desc;
    bodies_[id].entity_id = id;
    velocities_[id] = {};
    Log::write(LogLevel::Debug, "Physics", "Added rigid body: " + id.to_string());
    return id;
}

bool RigidBodyManager::remove_body(const UUID& body_id) {
    auto it = bodies_.find(body_id);
    if (it == bodies_.end()) return false;
    bodies_.erase(it);
    velocities_.erase(body_id);
    Log::write(LogLevel::Debug, "Physics", "Removed rigid body: " + body_id.to_string());
    return true;
}

std::optional<RigidBodyDesc> RigidBodyManager::get_body(const UUID& body_id) const {
    auto it = bodies_.find(body_id);
    if (it == bodies_.end()) return std::nullopt;
    return it->second;
}

void RigidBodyManager::set_velocity(const UUID& body_id, f32 vx, f32 vy, f32 vz) {
    auto it = velocities_.find(body_id);
    if (it != velocities_.end()) {
        it->second = {vx, vy, vz};
    }
}

BodyVelocity RigidBodyManager::get_velocity(const UUID& body_id) const {
    auto it = velocities_.find(body_id);
    if (it != velocities_.end()) return it->second;
    return {};
}

void RigidBodyManager::apply_force(const UUID& body_id, f32 fx, f32 fy, f32 fz) {
    // Stub: in a real implementation this would apply force through Jolt
    Log::write(LogLevel::Debug, "Physics",
        "apply_force to " + body_id.to_string() +
        " (" + std::to_string(fx) + ", " + std::to_string(fy) + ", " + std::to_string(fz) + ") (stub)");
}

} // namespace kepler::physics
