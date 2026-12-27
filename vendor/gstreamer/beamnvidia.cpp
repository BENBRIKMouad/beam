/* The NVIDIA encoders of GStreamer that beam uses, without the rest of the nvcodec plugin.
 *
 * This library is free software; you can redistribute it and/or
 * modify it under the terms of the GNU Library General Public
 * License as published by the Free Software Foundation; either
 * version 2 of the License, or (at your option) any later version.
 */
#include <gst/gst.h>
#include <gst/cuda/gstcuda.h>
#include <gst/d3d11/gstd3d11.h>
#include <wrl.h>
#include "gstnvenc.h"
#include "gstnvh265encoder.h"
#include "gstnvav1encoder.h"

extern "C" {
GST_DEBUG_CATEGORY (gst_nvcodec_debug);
GST_DEBUG_CATEGORY (gst_nvenc_debug);
}

using namespace Microsoft::WRL;

static gboolean
plugin_init (GstPlugin * plugin)
{
  ComPtr < IDXGIFactory1 > factory;
  guint major, minor;

  GST_DEBUG_CATEGORY_INIT (gst_nvcodec_debug, "nvcodec", 0, "nvcodec");
  GST_DEBUG_CATEGORY_INIT (gst_nvenc_debug, "nvenc", 0, "nvenc");

  /* No NVIDIA card or no driver is not an error */
  if (!gst_cuda_load_library () || !gst_nvenc_load_library (&major, &minor))
    return TRUE;
  if (FAILED (CreateDXGIFactory1 (IID_PPV_ARGS (&factory))))
    return TRUE;

  for (UINT i = 0;; i++) {
    ComPtr < IDXGIAdapter1 > adapter;
    DXGI_ADAPTER_DESC desc;

    if (FAILED (factory->EnumAdapters1 (i, &adapter)))
      break;
    if (FAILED (adapter->GetDesc (&desc)) || desc.VendorId != 0x10de)
      continue;

    auto device = gst_d3d11_device_new_for_adapter_luid
        (gst_d3d11_luid_to_int64 (&desc.AdapterLuid),
        D3D11_CREATE_DEVICE_BGRA_SUPPORT);
    if (!device)
      continue;
    gst_nv_h265_encoder_register_d3d11 (plugin, device, GST_RANK_NONE);
    gst_nv_av1_encoder_register_d3d11 (plugin, device, GST_RANK_NONE);
    gst_object_unref (device);
  }

  return TRUE;
}

GST_PLUGIN_DEFINE (GST_VERSION_MAJOR, GST_VERSION_MINOR, beamnvidia,
    "NVIDIA encoders for beam", plugin_init, VERSION, "LGPL", GST_PACKAGE_NAME,
    GST_PACKAGE_ORIGIN)
