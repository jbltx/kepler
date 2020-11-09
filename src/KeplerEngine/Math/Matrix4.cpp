#include <KeplerEngine/Math/Matrix4.h>

using namespace KeplerEngine;

///////////////////////////////////////////////////////////////////////////////

Matrix4::Matrix4(
    const Vector3& col1,
    const Vector3& col2,
    const Vector3& col3,
    const Vector3& col4)
{
}

Matrix4::Matrix4()
    : Matrix4({0,0,0}, { 0,0,0 }, {0, 0, 0}, {0, 0, 0})
{
}

Matrix4 Matrix4::operator*(const Matrix4& other)
{
    return Matrix4(); //todo(jbltx)
}

Vector4 Matrix4::column(int index) const
{
    return Vector4(); //todo(jbltx)
}

Matrix4 Matrix4::LookAt(Vector3 position, Vector3 target, Vector3 up)
{
    return Matrix4(); //todo(jbltx)
}

Matrix4 Matrix4::Perspective(float fov, float ratio, float near, float far)
{
    return Matrix4(); //todo(jbltx)
}

Matrix4 Matrix4::RotationY(float angle)
{
    return Matrix4(); //todo(jbltx)
}