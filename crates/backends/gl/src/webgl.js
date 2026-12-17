// Each backend owns its table, even when several use one WebGL context.
// Slot zero is WebGL's null binding. A program owns its uniform locations.
export class Driver {
  constructor(gl) {
    this.gl = gl;
    this.objects = [null];
    this.free = [];
    this.locations = new Map();
  }

  store(object) {
    if (!object) return 0;
    const id = this.free.pop() ?? this.objects.length;
    this.objects[id] = object;
    return id;
  }

  take(id) {
    const object = this.objects[id];
    this.objects[id] = null;
    this.free.push(id);
    return object;
  }

  create(kind) {
    const gl = this.gl;
    switch (kind) {
      case 1:
        return this.store(gl.createBuffer());
      case 2:
        return this.store(gl.createTexture());
      case 3:
        return this.store(gl.createSampler());
      case 4:
        return this.store(gl.createVertexArray());
      case 5:
        return this.store(gl.createFramebuffer());
      case 6:
        return this.store(gl.createProgram());
      default:
        return this.store(gl.createShader(kind));
    }
  }

  framebuffer(id) {
    return this.objects[id];
  }

  source(id, source) {
    this.gl.shaderSource(this.objects[id], source);
  }

  compile(id) {
    this.gl.compileShader(this.objects[id]);
  }

  compiled(id) {
    return this.gl.getShaderParameter(this.objects[id], this.gl.COMPILE_STATUS);
  }

  shaderLog(id) {
    return this.gl.getShaderInfoLog(this.objects[id]) ?? "";
  }

  attach(program, shader) {
    this.gl.attachShader(this.objects[program], this.objects[shader]);
  }

  link(id) {
    this.gl.linkProgram(this.objects[id]);
  }

  parameter(id, name) {
    return this.gl.getProgramParameter(this.objects[id], name);
  }

  programLog(id) {
    return this.gl.getProgramInfoLog(this.objects[id]) ?? "";
  }

  blockName(id, index) {
    return this.gl.getActiveUniformBlockName(this.objects[id], index) ?? "";
  }

  blockParameter(id, index, name) {
    return this.gl.getActiveUniformBlockParameter(
      this.objects[id],
      index,
      name,
    );
  }

  uniform(id, name) {
    const slot = this.store(this.gl.getUniformLocation(this.objects[id], name));
    if (slot) {
      let locations = this.locations.get(id);
      if (!locations) this.locations.set(id, (locations = []));
      locations.push(slot);
    }
    return slot;
  }

  attribute(id, name) {
    return this.gl.getAttribLocation(this.objects[id], name);
  }

  // Both views borrow the Wasm slice only for this call. A later call can
  // see different backing memory after memory.grow.
  execute(w) {
    const gl = this.gl;
    const objects = this.objects;
    const f = new Float32Array(w.buffer, w.byteOffset, w.length);
    let i = 0;
    while (i < w.length) {
      switch (w[i++]) {
        case 1:
          gl.enable(w[i++]);
          break;
        case 2:
          gl.disable(w[i++]);
          break;
        case 3:
          gl.useProgram(objects[w[i++]]);
          break;
        case 4:
          gl.bindVertexArray(objects[w[i++]]);
          break;
        case 5:
          gl.bindFramebuffer(w[i++], objects[w[i++]]);
          break;
        case 6:
          gl.bindTexture(w[i++], objects[w[i++]]);
          break;
        case 7:
          gl.activeTexture(w[i++]);
          break;
        case 8:
          gl.bindSampler(w[i++], objects[w[i++]]);
          break;
        case 9:
          gl.bindBufferRange(w[i++], w[i++], objects[w[i++]], w[i++], w[i++]);
          break;
        case 10:
          gl.uniform1i(objects[w[i++]], w[i++] | 0);
          break;
        case 11:
          gl.drawElements(w[i++], w[i++], w[i++], w[i++]);
          break;
        case 12:
          gl.drawElementsInstanced(w[i++], w[i++], w[i++], w[i++], w[i++]);
          break;
        case 13:
          gl.depthFunc(w[i++]);
          break;
        case 14:
          gl.depthMask(!!w[i++]);
          break;
        case 15:
          gl.depthRange(f[i++], f[i++]);
          break;
        case 16:
          gl.stencilOp(w[i++], w[i++], w[i++]);
          break;
        case 17:
          gl.stencilFunc(w[i++], w[i++] | 0, w[i++]);
          break;
        case 18:
          gl.stencilMask(w[i++]);
          break;
        case 19:
          gl.blendColor(f[i++], f[i++], f[i++], f[i++]);
          break;
        case 20:
          gl.blendEquation(w[i++]);
          break;
        case 21:
          gl.blendFunc(w[i++], w[i++]);
          break;
        case 22:
          gl.colorMask(!!w[i++], !!w[i++], !!w[i++], !!w[i++]);
          break;
        case 23:
          gl.cullFace(w[i++]);
          break;
        case 24:
          gl.frontFace(w[i++]);
          break;
        case 25:
          gl.scissor(w[i++] | 0, w[i++] | 0, w[i++], w[i++]);
          break;
        case 26:
          gl.viewport(w[i++] | 0, w[i++] | 0, w[i++], w[i++]);
          break;
        case 27:
          gl.lineWidth(f[i++]);
          break;
        case 28:
          gl.pixelStorei(w[i++], w[i++]);
          break;
        case 29:
          gl.clearColor(f[i++], f[i++], f[i++], f[i++]);
          break;
        case 30:
          gl.clearDepth(f[i++]);
          break;
        case 31:
          gl.clearStencil(w[i++] | 0);
          break;
        case 32:
          gl.clear(w[i++]);
          break;
        case 33:
          gl.bindBuffer(w[i++], objects[w[i++]]);
          break;
        case 34:
          gl.bufferData(w[i++], w[i++], w[i++]);
          break;
        case 35:
          gl.enableVertexAttribArray(w[i++]);
          break;
        case 36:
          gl.vertexAttribPointer(
            w[i++],
            w[i++],
            w[i++],
            !!w[i++],
            w[i++],
            w[i++],
          );
          break;
        case 37:
          gl.vertexAttribDivisor(w[i++], w[i++]);
          break;
        case 38:
          gl.framebufferTexture2D(
            w[i++],
            w[i++],
            w[i++],
            objects[w[i++]],
            w[i++],
          );
          break;
        case 39:
          gl.readBuffer(w[i++]);
          break;
        case 40:
          gl.texImage2D(
            gl.TEXTURE_2D,
            w[i++],
            w[i++],
            w[i++],
            w[i++],
            0,
            w[i++],
            w[i++],
            null,
          );
          break;
        case 41:
          gl.texParameteri(w[i++], w[i++], w[i++]);
          break;
        case 42:
          gl.generateMipmap(w[i++]);
          break;
        case 43:
          gl.samplerParameteri(objects[w[i++]], w[i++], w[i++]);
          break;
        case 44:
          gl.samplerParameterf(objects[w[i++]], w[i++], f[i++]);
          break;
        case 45:
          gl.uniformBlockBinding(objects[w[i++]], w[i++], w[i++]);
          break;
        case 46:
          gl.deleteBuffer(this.take(w[i++]));
          break;
        case 47:
          gl.deleteTexture(this.take(w[i++]));
          break;
        case 48:
          gl.deleteSampler(this.take(w[i++]));
          break;
        case 49:
          gl.deleteVertexArray(this.take(w[i++]));
          break;
        case 50:
          gl.deleteFramebuffer(this.take(w[i++]));
          break;
        case 51: {
          const id = w[i++];
          const locations = this.locations.get(id);
          if (locations) {
            for (const location of locations) this.take(location);
            this.locations.delete(id);
          }
          gl.deleteProgram(this.take(id));
          break;
        }
        case 52:
          gl.deleteShader(this.take(w[i++]));
          break;
        case 53: {
          const count = w[i++];
          gl.drawBuffers(w.subarray(i, i + count));
          i += count;
          break;
        }
        case 54: {
          const target = w[i++];
          const count = w[i++];
          gl.invalidateFramebuffer(target, w.subarray(i, i + count));
          i += count;
          break;
        }
        case 55: {
          const offset = w[i++];
          const count = w[i++];
          gl.bufferSubData(gl.UNIFORM_BUFFER, offset, w, i, count);
          i += count;
          break;
        }
        default:
          throw new Error("Unknown WebGL2 command");
      }
    }
  }
}

// A host sharing this context can leave state the renderer doesn't cache.
export function resetHostState(gl) {
  gl.bindBuffer(gl.PIXEL_UNPACK_BUFFER, null);
  gl.bindBuffer(gl.PIXEL_PACK_BUFFER, null);
  gl.pixelStorei(gl.UNPACK_ROW_LENGTH, 0);
  gl.pixelStorei(gl.UNPACK_SKIP_PIXELS, 0);
  gl.pixelStorei(gl.UNPACK_SKIP_ROWS, 0);
  gl.pixelStorei(gl.UNPACK_IMAGE_HEIGHT, 0);
  gl.pixelStorei(gl.UNPACK_SKIP_IMAGES, 0);
  gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, 0);
  gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, 0);
  gl.disable(gl.POLYGON_OFFSET_FILL);
  gl.disable(gl.RASTERIZER_DISCARD);
  gl.disable(gl.SAMPLE_COVERAGE);
  gl.disable(gl.SAMPLE_ALPHA_TO_COVERAGE);
}
