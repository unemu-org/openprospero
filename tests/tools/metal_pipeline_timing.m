// Copyright (c) 2026 Mikołaj Mikołajczyk
// SPDX-License-Identifier: BSD-2-Clause

// Standalone host diagnostic; never linked into opgpu. See README.md here.
// JSONL is flushed before and after each potentially slow Metal API call.
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <time.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static double now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (double)t.tv_sec + (double)t.tv_nsec / 1e9;
}

static void emit(NSDictionary *record) {
    NSData *data = [NSJSONSerialization dataWithJSONObject:record
                                                  options:NSJSONWritingSortedKeys error:NULL];
    fwrite(data.bytes, 1, data.length, stdout);
    fputc('\n', stdout);
    fflush(stdout);
}

static void fail(NSString *message) {
    emit(@{@"event": @"error", @"message": message});
    exit(1);
}

static double begin(NSString *stage, NSString *operation) {
    emit(@{@"event": @"begin", @"stage": stage, @"operation": operation});
    return now();
}

static double end(NSString *stage, NSString *operation, double start, BOOL ok, NSError *error) {
    double us = (now() - start) * 1e6;
    NSMutableDictionary *r = [@{@"event": @"end", @"stage": stage,
        @"operation": operation, @"elapsed_us": @(us), @"success": @(ok)} mutableCopy];
    if (error) r[@"diagnostic"] = error.localizedDescription;
    emit(r);
    if (!ok) fail([NSString stringWithFormat:@"%@: %@ failed", stage, operation]);
    return us;
}

static void usage(void) {
    puts("Usage: metal_pipeline_timing source|metallib VERTEX_FILE FRAGMENT_FILE [options]\n"
         "  --vertex-entry NAME    default main0 (MoltenVK/SPIRV-Cross)\n"
         "  --fragment-entry NAME  default main0\n"
         "  --depth none|d16       default none; opgpu uses optional D16Unorm\n"
         "  --blend off|alpha|alpha-src   default off; alpha-src also multiplies source alpha\n"
         "  --write-mask N         Vulkan RGBA bits 0..15, default 15\n"
         "  --math safe|relaxed|fast      default safe (source mode only)\n"
         "  --language 3.0|3.1|3.2  default 3.0 (source mode only)\n"
         "  --invariant            preserve position invariance (source mode only)\n"
         "  --describe             read inputs and print settings WITHOUT contacting Metal\n"
         "Fixed: BGRA8Unorm, one sample, triangle topology, no vertex attributes or stencil.\n"
         "Output: JSONL timings for device, each library, each function, then linked pipeline.\n"
         "No command queue, render pass or GPU draw is created. OS caches may affect timings.");
}

static id<MTLLibrary> library(id<MTLDevice> device, BOOL sourceMode, NSData *data,
                             NSString *source, MTLCompileOptions *options, NSString *stage,
                             double *us) {
    NSError *error = nil;
    NSString *op = sourceMode ? @"newLibraryWithSource" : @"newLibraryWithData";
    double start = begin(stage, op);
    id<MTLLibrary> result;
    if (sourceMode) {
        result = [device newLibraryWithSource:source options:options error:&error];
    } else {
        // File IO is measured separately. COPY ensures dispatch data owns the bytes.
        void *bytes = malloc(data.length);
        if (!bytes) fail(@"metallib allocation failed");
        memcpy(bytes, data.bytes, data.length);
        dispatch_data_t binary = dispatch_data_create(bytes, data.length, NULL,
                                                       DISPATCH_DATA_DESTRUCTOR_FREE);
        // The copy above is intentionally excluded from the API interval.
        start = now();
        result = [device newLibraryWithData:binary error:&error];
    }
    *us = end(stage, op, start, result != nil, error);
    return result;
}

static id<MTLFunction> function(id<MTLLibrary> lib, NSString *name, NSString *stage,
                               MTLFunctionType expected, double *us) {
    double start = begin(stage, @"newFunctionWithName");
    id<MTLFunction> f = [lib newFunctionWithName:name];
    *us = end(stage, @"newFunctionWithName", start, f != nil, nil);
    if (f.functionType != expected) fail([stage stringByAppendingString:@": wrong function type"]);
    for (MTLFunctionConstant *c in f.functionConstantsDictionary.allValues) {
        if (c.required) fail(@"Required function constants are unsupported; use an unspecialized dump");
    }
    return f;
}

int main(int argc, const char **argv) {
    @autoreleasepool {
        if (argc == 2 && strcmp(argv[1], "--help") == 0) { usage(); return 0; }
        if (argc < 4) { usage(); return 2; }
        NSString *mode = @(argv[1]);
        if (![@[@"source", @"metallib"] containsObject:mode]) fail(@"Expected source or metallib mode");
        BOOL sourceMode = [mode isEqual:@"source"];
        NSMutableDictionary *opts = [@{@"--vertex-entry": @"main0", @"--fragment-entry": @"main0",
            @"--depth": @"none", @"--blend": @"off", @"--write-mask": @"15",
            @"--math": @"safe", @"--language": @"3.0"} mutableCopy];
        BOOL describe = NO, invariant = NO, sourceOptions = NO;
        for (int i = 4; i < argc; ++i) {
            NSString *key = @(argv[i]);
            if ([key isEqual:@"--describe"]) { describe = YES; continue; }
            if ([key isEqual:@"--invariant"]) { invariant = YES; sourceOptions = YES; continue; }
            if (!opts[key] || i + 1 == argc) fail([@"Unknown or incomplete option: " stringByAppendingString:key]);
            opts[key] = @(argv[++i]);
            sourceOptions |= [@[@"--math", @"--language"] containsObject:key];
        }
        if (!sourceMode && sourceOptions) fail(@"Math/language/invariance are baked into the metallib");
        if (![@[@"none", @"d16"] containsObject:opts[@"--depth"]] ||
            ![@[@"off", @"alpha", @"alpha-src"] containsObject:opts[@"--blend"]] ||
            ![@[@"safe", @"relaxed", @"fast"] containsObject:opts[@"--math"]] ||
            ![@[@"3.0", @"3.1", @"3.2"] containsObject:opts[@"--language"]]) fail(@"Invalid option value");
        NSScanner *scanner = [NSScanner scannerWithString:opts[@"--write-mask"]];
        int mask;
        if (![scanner scanInt:&mask] || !scanner.isAtEnd || mask < 0 || mask > 15) fail(@"Write mask must be 0..15");

        NSString *paths[2] = {@(argv[2]), @(argv[3])};
        NSData *data[2];
        NSString *sources[2] = {nil, nil};
        double start = now();
        for (int i = 0; i < 2; ++i) {
            NSError *error = nil;
            data[i] = [NSData dataWithContentsOfFile:paths[i] options:0 error:&error];
            if (!data[i] || data[i].length == 0) fail(error.localizedDescription ?: @"Empty input");
            if (sourceMode) {
                sources[i] = [[NSString alloc] initWithData:data[i] encoding:NSUTF8StringEncoding];
                if (!sources[i]) fail(@"MSL must be UTF-8");
            }
        }
        emit(@{@"event": @"inputs", @"mode": mode, @"vertex": paths[0], @"fragment": paths[1],
            @"vertex_bytes": @(data[0].length), @"fragment_bytes": @(data[1].length),
            @"read_us": @((now() - start) * 1e6), @"options": opts,
            @"source_compile_options_applied": @(sourceMode),
            @"invariant": @(invariant), @"color": @"BGRA8Unorm", @"samples": @1,
            @"topology": @"triangle", @"vertex_attributes": @0, @"stencil": @"none",
            @"os": NSProcessInfo.processInfo.operatingSystemVersionString});
        if (describe) return 0;

        start = begin(@"device", @"MTLCreateSystemDefaultDevice");
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        end(@"device", @"MTLCreateSystemDefaultDevice", start, device != nil, nil);
        emit(@{@"event": @"device", @"name": device.name, @"registry_id": @(device.registryID)});

        MTLCompileOptions *compile = [MTLCompileOptions new];
        // Language versions encode major<<16 | minor, not a decimal fraction.
        NSArray *version = [opts[@"--language"] componentsSeparatedByString:@"."];
        compile.languageVersion = (MTLLanguageVersion)(([version[0] integerValue] << 16) | [version[1] integerValue]);
        compile.preserveInvariance = invariant;
        if (@available(macOS 15.0, *)) {
            compile.mathMode = [opts[@"--math"] isEqual:@"safe"] ? MTLMathModeSafe :
                ([opts[@"--math"] isEqual:@"relaxed"] ? MTLMathModeRelaxed : MTLMathModeFast);
            compile.mathFloatingPointFunctions = [opts[@"--math"] isEqual:@"fast"] ?
                MTLMathFloatingPointFunctionsFast : MTLMathFloatingPointFunctionsPrecise;
        } else {
            if ([opts[@"--math"] isEqual:@"relaxed"]) fail(@"Relaxed math requires macOS 15");
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
            compile.fastMathEnabled = [opts[@"--math"] isEqual:@"fast"];
#pragma clang diagnostic pop
        }
        double libUS[2], fnUS[2];
        id<MTLLibrary> vs = library(device, sourceMode, data[0], sources[0], compile, @"vertex", &libUS[0]);
        id<MTLFunction> vf = function(vs, opts[@"--vertex-entry"], @"vertex", MTLFunctionTypeVertex, &fnUS[0]);
        id<MTLLibrary> fs = library(device, sourceMode, data[1], sources[1], compile, @"fragment", &libUS[1]);
        id<MTLFunction> ff = function(fs, opts[@"--fragment-entry"], @"fragment", MTLFunctionTypeFragment, &fnUS[1]);
        MTLRenderPipelineDescriptor *p = [MTLRenderPipelineDescriptor new];
        p.label = @"opgpu standalone timing";
        p.vertexFunction = vf;
        p.fragmentFunction = ff;
        p.inputPrimitiveTopology = MTLPrimitiveTopologyClassTriangle;
        p.rasterSampleCount = 1;
        p.depthAttachmentPixelFormat = [opts[@"--depth"] isEqual:@"d16"] ? MTLPixelFormatDepth16Unorm : MTLPixelFormatInvalid;
        MTLRenderPipelineColorAttachmentDescriptor *c = p.colorAttachments[0];
        c.pixelFormat = MTLPixelFormatBGRA8Unorm;
        // Vulkan uses R=1/G=2/B=4/A=8; Metal's bit ordering is reversed.
        c.writeMask = ((mask & 1) ? MTLColorWriteMaskRed : 0) |
            ((mask & 2) ? MTLColorWriteMaskGreen : 0) | ((mask & 4) ? MTLColorWriteMaskBlue : 0) |
            ((mask & 8) ? MTLColorWriteMaskAlpha : 0);
        c.blendingEnabled = ![opts[@"--blend"] isEqual:@"off"];
        c.sourceRGBBlendFactor = MTLBlendFactorSourceAlpha;
        c.destinationRGBBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
        c.sourceAlphaBlendFactor = [opts[@"--blend"] isEqual:@"alpha-src"] ? MTLBlendFactorSourceAlpha : MTLBlendFactorOne;
        c.destinationAlphaBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
        NSError *error = nil;
        start = begin(@"pipeline", @"newRenderPipelineStateWithDescriptor");
        id<MTLRenderPipelineState> pipeline = [device newRenderPipelineStateWithDescriptor:p error:&error];
        double pipelineUS = end(@"pipeline", @"newRenderPipelineStateWithDescriptor", start, pipeline != nil, error);
        emit(@{@"event": @"summary", @"vertex_library_us": @(libUS[0]), @"vertex_function_us": @(fnUS[0]),
            @"fragment_library_us": @(libUS[1]), @"fragment_function_us": @(fnUS[1]),
            @"pipeline_us": @(pipelineUS), @"metal_api_us": @(libUS[0] + fnUS[0] + libUS[1] + fnUS[1] + pipelineUS)});
        return 0;
    }
}
