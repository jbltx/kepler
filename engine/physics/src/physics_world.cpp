#include "kepler/physics/physics_world.hpp"

namespace kepler::physics {

bool PhysicsWorld::initialize(const PhysicsConfig& config) {
    if (initialized_) return false;
    config_ = config;
    Log::write(LogLevel::Info, "Physics", "Physics world initialized (Jolt stub)");
    Log::write(LogLevel::Info, "Physics",
        "Gravity: " + std::to_string(config.gravity_y) +
        " max_bodies: " + std::to_string(config.max_bodies) +
        " timestep: " + std::to_string(config.fixed_timestep));
    initialized_ = true;
    return true;
}

void PhysicsWorld::shutdown() {
    if (!initialized_) return;
    Log::write(LogLevel::Info, "Physics", "Physics world shut down");
    initialized_ = false;
    body_count_ = 0;
    accumulated_time_ = 0.0f;
    simulation_time_ = 0.0f;
}

void PhysicsWorld::step(f32 delta_time) {
    if (!initialized_) return;

    accumulated_time_ += delta_time;
    while (accumulated_time_ >= config_.fixed_timestep) {
        // In a real implementation, Jolt would step here
        accumulated_time_ -= config_.fixed_timestep;
        simulation_time_ += config_.fixed_timestep;
    }
}

} // namespace kepler::physics
