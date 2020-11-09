#include <KeplerEngine/Graphics/IRenderPipeline.h>

using namespace KeplerEngine;

RenderingContext* IRenderPipeline::renderingContext() const
{
	return m_pRenderingContext;
}

void IRenderPipeline::setRenderingContext(RenderingContext* context)
{
	m_pRenderingContext = context;
}