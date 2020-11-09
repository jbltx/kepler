#pragma once

#include "Vector3.h"
#include "Vector4.h"

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT Matrix4
    {
    public:
        Matrix4(
            const Vector3 &col1, 
            const Vector3 &col2, 
            const Vector3 &col3, 
            const Vector3 &col4);
        Matrix4();
        inline Matrix4 operator *(const Matrix4& other);

        static Matrix4 LookAt(Vector3 position, Vector3 target, Vector3 up);
        static Matrix4 Perspective(float fov, float ratio, float near, float far);
        static Matrix4 RotationY(float angle);
        

        Vector4 column(int index) const;
    private:
        float m_data[16];
    };
} // namespace KeplerEngine
