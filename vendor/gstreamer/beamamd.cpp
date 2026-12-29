/* The HEVC encoder for AMD of GStreamer that beam uses, without the rest of the amfcodec plugin.
 *
 * This library is free software; you can redistribute it and/or
 * modify it under the terms of the GNU Library General Public
 * License as published by the Free Software Foundation; either
 * version 2 of the License, or (at your option) any later version.
 */
#include <gst/gst.h>
#include <gst/d3d11/gstd3d11.h>
#include <wrl.h>
#include <core/Factory.h>
#include "gstamfutils.h"
#include "gstamfh265enc.h"

using namespace Microsoft::WRL;
using namespace amf;

static gboolean
plugin_init (GstPlugin * plugin)
{
  ComPtr < IDXGIFactory1 > factory;

  /* No AMD card or no driver is not an error */
  if (!gst_amf_init_once () || !gst_amf_get_factory ())
    return TRUE;
  if (FAILED (CreateDXGIFactory1 (IID_PPV_ARGS (&factory))))
    return TRUE;
  auto amf_factory = (AMFFactory *) gst_amf_get_factory ();

  for (UINT i = 0;; i++) {
    ComPtr < IDXGIAdapter1 > adapter;
    DXGI_ADAPTER_DESC desc;
    AMFContextPtr context;

    if (FAILED (factory->EnumAdapters1 (i, &adapter)))
      break;
    if (FAILED (adapter->GetDesc (&desc)) ||
        (desc.VendorId != 0x1002 && desc.VendorId != 0x1022))
      continue;

    auto device = gst_d3d11_device_new_for_adapter_luid
        (gst_d3d11_luid_to_int64 (&desc.AdapterLuid),
        D3D11_CREATE_DEVICE_BGRA_SUPPORT);
    if (!device)
      continue;
    if (amf_factory->CreateContext (&context) == AMF_OK
        && context->InitDX11 (gst_d3d11_device_get_device_handle (device),
            AMF_DX11_1) == AMF_OK)
      gst_amf_h265_enc_register_d3d11 (plugin, device, context.GetPtr (),
          GST_RANK_NONE);
    gst_object_unref (device);
  }

  return TRUE;
}

GST_PLUGIN_DEFINE (GST_VERSION_MAJOR, GST_VERSION_MINOR, beamamd,
    "AMD encoder for beam", plugin_init, VERSION, "LGPL", GST_PACKAGE_NAME,
    GST_PACKAGE_ORIGIN)
