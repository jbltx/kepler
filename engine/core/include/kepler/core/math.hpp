#pragma once

#include <glm/glm.hpp>
#include <glm/gtc/quaternion.hpp>
#include <glm/gtc/matrix_transform.hpp>
#include <glm/gtc/type_ptr.hpp>

namespace kepler {

using Vec2 = glm::vec2;
using Vec3 = glm::vec3;
using Vec4 = glm::vec4;

using Mat3 = glm::mat3;
using Mat4 = glm::mat4;

using Quat = glm::quat;

/// A 3D transform represented as position, rotation, and scale.
struct Transform {
    Vec3 position{0.0f, 0.0f, 0.0f};
    Quat rotation{1.0f, 0.0f, 0.0f, 0.0f}; // identity
    Vec3 scale{1.0f, 1.0f, 1.0f};

    /// Compose a 4×4 model matrix from this transform.
    [[nodiscard]] Mat4 to_matrix() const {
        Mat4 m = glm::translate(Mat4{1.0f}, position);
        m *= glm::mat4_cast(rotation);
        m = glm::scale(m, scale);
        return m;
    }
};

} // namespace kepler
