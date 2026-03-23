#pragma once

#include "kepler/core/types.hpp"
#include "kepler/core/log.hpp"

namespace kepler::physics {

/// Configuration for the physics simulation (Jolt-style).
struct PhysicsConfig {
    f32 gravity_y = -9.81f;
    u32 max_bodies = 10240;
    u32 max_body_pairs = 65536;
    u32 max_contact_constraints = 10240;
    f32 fixed_timestep = 1.0f / 60.0f;
};

/// PhysicsWorld stub — manages the Jolt physics simulation.
/// All methods are stubs that log their calls until Jolt is integrated.
class PhysicsWorld {
public:
    /// Initialize the physics world with the given configuration.
    bool initialize(const PhysicsConfig& config = {});

    /// Shut down the physics world.
    void shutdown();

    /// Step the simulation by the given delta time.
    /// Uses fixed-timestep accumulation internally.
    void step(f32 delta_time);

    /// Get the number of active bodies in the simulation.
    [[nodiscard]] u32 body_count() const { return body_count_; }

    /// Get the accumulated simulation time.
    [[nodiscard]] f32 simulation_time() const { return simulation_time_; }

    [[nodiscard]] bool is_initialized() const { return initialized_; }
    [[nodiscard]] const PhysicsConfig& config() const { return config_; }

private:
    PhysicsConfig config_;
    bool initialized_ = false;
    u32 body_count_ = 0;
    f32 accumulated_time_ = 0.0f;
    f32 simulation_time_ = 0.0f;
};

} // namespace kepler::physics
