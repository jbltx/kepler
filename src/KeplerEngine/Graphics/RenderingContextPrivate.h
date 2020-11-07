#pragma once

namespace KeplerEngine
{
	class RenderingContext;

	class RenderingContextPrivate
	{
	public:
		explicit RenderingContextPrivate(RenderingContext* renderingCtx);

    private:
        RenderingContext* q = nullptr;
	};
}