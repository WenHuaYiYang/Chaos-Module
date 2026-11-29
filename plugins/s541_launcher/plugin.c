/* SPDX-License-Identifier: AGPL-3.0-only */
#ifndef PLUGIN_ID
#error "Build Super Launcher with --id s541launcher"
#endif
#define PLUGIN_PAGE_CALLBACK s541_mount
#define PLUGIN_FEATURE_CALLBACK s541_feature
#define PLUGIN_VERSION "1.0.1"
#include "../native_sdk/module.inc"
