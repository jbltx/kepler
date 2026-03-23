#include "kepler/physics/collision.hpp"

namespace kepler::physics {

std::optional<RaycastHit> CollisionSystem::raycast(
    f32 /*origin_x*/, f32 /*origin_y*/, f32 /*origin_z*/,
    f32 /*dir_x*/, f32 /*dir_y*/, f32 /*dir_z*/,
    f32 /*max_distance*/) const
{
    Log::write(LogLevel::Debug, "Physics", "raycast (stub — no hit)");
    return std::nullopt;
}

void CollisionSystem::add_contact(const ContactPoint& contact) {
    contacts_.push_back(contact);
}

void CollisionSystem::clear_contacts() {
    contacts_.clear();
}

} // namespace kepler::physics
